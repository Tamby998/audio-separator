// Transcription de la piste de voix : texte brut + sous-titres SRT.
use crate::audio::{self, Audio};
use anyhow::{anyhow, Result};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Whisper ne sait travailler qu'a 16 kHz, en mono.
pub const TAUX_WHISPER: u32 = 16_000;

pub struct Paroles {
    pub texte: String,
    pub srt: String,
    pub langue: String,
    pub nb_lignes: usize,
}

/// Langue de la transcription. Whisper reconnait mal le chant malgache et
/// se trompe souvent de langue tout seul : mieux vaut la lui dire.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Langue {
    Auto,
    Malgache,
    Francais,
    Anglais,
}

impl Langue {
    pub fn code(self) -> &'static str {
        match self {
            Langue::Auto => "auto",
            Langue::Malgache => "mg",
            Langue::Francais => "fr",
            Langue::Anglais => "en",
        }
    }

    pub fn nom(self) -> &'static str {
        match self {
            Langue::Auto => "reconnue seule",
            Langue::Malgache => "malgache",
            Langue::Francais => "francais",
            Langue::Anglais => "anglais",
        }
    }

    pub fn depuis_texte(texte: &str) -> Option<Self> {
        match texte.trim().to_lowercase().as_str() {
            "auto" => Some(Langue::Auto),
            "mg" | "malgache" | "malagasy" => Some(Langue::Malgache),
            "fr" | "francais" | "français" | "french" => Some(Langue::Francais),
            "en" | "anglais" | "english" => Some(Langue::Anglais),
            _ => None,
        }
    }

    pub const TOUTES: [Langue; 4] = [
        Langue::Auto,
        Langue::Malgache,
        Langue::Francais,
        Langue::Anglais,
    ];
}

pub fn transcrire(
    voix: &Audio,
    chemin_modele: &Path,
    langue: Langue,
    avancement: Arc<dyn Fn(f32) + Send + Sync>,
    interrompu: Arc<AtomicBool>,
) -> Result<Paroles> {
    // Sans ce branchement, whisper.cpp ecrit des pages de diagnostic sur la
    // sortie d'erreur : inutile dans une fenetre.
    whisper_rs::install_logging_hooks();

    let echantillons = en_mono_16k(voix);
    if echantillons.is_empty() {
        return Err(anyhow!("piste de voix vide"));
    }

    let mut options = WhisperContextParameters::default();
    options.use_gpu(true);
    let contexte = WhisperContext::new_with_params(chemin_modele, options)
        .map_err(|e| anyhow!("chargement du modele de paroles : {e}"))?;
    let mut etat = contexte
        .create_state()
        .map_err(|e| anyhow!("initialisation de la transcription : {e}"))?;

    let fils = std::thread::available_parallelism()
        .map(|n| n.get() as i32)
        .unwrap_or(4);

    let mut parametres = FullParams::new(SamplingStrategy::Greedy { best_of: 5 });
    parametres.set_n_threads(fils);
    parametres.set_language(Some(langue.code()));
    parametres.set_translate(false);
    // Sans cela, whisper reinjecte son propre texte precedent et part en boucle :
    // c'est ce qui produit la meme phrase a chaque fenetre de 30 s.
    parametres.set_no_context(true);
    // Ignore les tokens qui ne sont pas de la parole (musique, bruits).
    parametres.set_suppress_nst(true);
    // Un segment dont le modele doute a ce point n'est pas du chant.
    parametres.set_no_speech_thold(0.6);
    parametres.set_entropy_thold(2.4);
    parametres.set_logprob_thold(-1.0);
    parametres.set_print_special(false);
    parametres.set_print_progress(false);
    parametres.set_print_realtime(false);
    parametres.set_print_timestamps(false);
    parametres.set_suppress_blank(true);
    // Lignes courtes : c'est ce qu'il faut pour projeter les paroles.
    // max_len exige les horodatages par mot cote whisper.cpp.
    parametres.set_token_timestamps(true);
    parametres.set_max_len(42);
    parametres.set_split_on_word(true);

    let suivi = avancement.clone();
    parametres.set_progress_callback_safe(move |pourcent: i32| {
        suivi((pourcent as f32 / 100.0).clamp(0.0, 1.0));
    });
    // set_abort_callback_safe de whisper-rs 0.16 enregistre le mauvais trampoline
    // (il relit un pointeur gras comme un pointeur fin) et fait planter le
    // decodage. On passe donc directement un drapeau, par l'API brute.
    unsafe {
        parametres.set_abort_callback(Some(arreter));
        parametres.set_abort_callback_user_data(Arc::as_ptr(&interrompu) as *mut c_void);
    }

    etat.full(parametres, &echantillons)
        .map_err(|e| anyhow!("transcription : {e}"))?;

    let langue = whisper_rs::get_lang_str(etat.full_lang_id_from_state())
        .unwrap_or("?")
        .to_string();

    let mut texte = String::new();
    let mut srt = String::new();
    let mut lignes: Vec<String> = Vec::new();
    let mut nb_lignes = 0;
    for segment in etat.as_iter() {
        let ligne = match segment.to_str_lossy() {
            Ok(t) => t.trim().to_string(),
            Err(_) => continue,
        };
        if ligne.is_empty() {
            continue;
        }
        nb_lignes += 1;
        lignes.push(ligne.clone());
        texte.push_str(&ligne);
        texte.push('\n');
        srt.push_str(&format!(
            "{nb_lignes}\n{} --> {}\n{ligne}\n\n",
            horodatage(segment.start_timestamp()),
            horodatage(segment.end_timestamp())
        ));
    }

    // Whisper invente une phrase passe-partout quand il n'a rien a transcrire
    // (par exemple "merci d'avoir regarde", apprise sur des fins de video) et la
    // repete a chaque fenetre. Mieux vaut ne rien rendre que rendre cela.
    if hallucination(&lignes) {
        return Ok(Paroles {
            texte: String::new(),
            srt: String::new(),
            langue,
            nb_lignes: 0,
        });
    }

    Ok(Paroles { texte, srt, langue, nb_lignes })
}

/// Vrai quand la transcription tourne en rond : presque toujours la meme ligne.
/// Un vrai refrain se repete aussi, mais au milieu d'autres lignes.
fn hallucination(lignes: &[String]) -> bool {
    if lignes.len() < 4 {
        return false;
    }
    let mut comptes: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for ligne in lignes {
        *comptes.entry(ligne.as_str()).or_insert(0) += 1;
    }
    let distinctes = comptes.len();
    let plus_frequente = comptes.values().copied().max().unwrap_or(0);
    let part = plus_frequente as f32 / lignes.len() as f32;
    // Deux phrases differentes en tout, ou une seule qui occupe tout le morceau.
    distinctes <= 2 || part >= 0.7
}

/// Rappel appele par whisper.cpp entre deux etapes de calcul.
/// `donnees` pointe sur l'AtomicBool que `interrompu` garde en vie.
unsafe extern "C" fn arreter(donnees: *mut c_void) -> bool {
    if donnees.is_null() {
        return false;
    }
    unsafe { (*(donnees as *const AtomicBool)).load(Ordering::Relaxed) }
}

/// Melange des canaux et passage a 16 kHz, avec remise a niveau : la voix
/// isolee est souvent bien plus faible que le melange d'origine.
fn en_mono_16k(voix: &Audio) -> Vec<f32> {
    let reduit = audio::reechantillonner(voix, TAUX_WHISPER);
    let longueur = reduit.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let nb = reduit.canaux.len().max(1) as f32;
    let mut mono: Vec<f32> = (0..longueur)
        .map(|i| {
            reduit
                .canaux
                .iter()
                .map(|c| c.get(i).copied().unwrap_or(0.0))
                .sum::<f32>()
                / nb
        })
        .collect();

    let crete = mono.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if crete > 1e-4 && crete < 0.9 {
        let gain = 0.9 / crete;
        for v in &mut mono {
            *v *= gain;
        }
    }
    mono
}

/// Horodatage SRT. whisper.cpp compte en centiemes de seconde.
fn horodatage(centiemes: i64) -> String {
    let ms = centiemes.max(0) * 10;
    let (h, reste) = (ms / 3_600_000, ms % 3_600_000);
    let (m, reste) = (reste / 60_000, reste % 60_000);
    let (s, ms) = (reste / 1_000, reste % 1_000);
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cas reel : sur un chant malgache, whisper a rendu douze fois la meme
    /// phrase turque. Il faut la refuser plutot que de l'ecrire dans paroles.txt.
    #[test]
    fn la_phrase_repetee_est_refusee() {
        let bouclee: Vec<String> = std::iter::repeat_n(
            "Izlediginiz icin tesekkur ederim.".to_string(),
            12,
        )
        .collect();
        assert!(hallucination(&bouclee));
    }

    #[test]
    fn un_vrai_chant_passe_le_filtre() {
        let mut vraies: Vec<String> = Vec::new();
        for couplet in 0..4 {
            vraies.push(format!("couplet {couplet} premiere ligne"));
            vraies.push(format!("couplet {couplet} deuxieme ligne"));
            // Un refrain qui revient : c'est normal.
            vraies.push("Andriamanitra fiadanana".to_string());
        }
        assert!(!hallucination(&vraies), "un refrain repete n'est pas une boucle");
        // Trop court pour juger : on laisse passer.
        assert!(!hallucination(&["une seule ligne".to_string()]));
    }

    #[test]
    fn les_codes_de_langue_se_lisent() {
        assert_eq!(Langue::depuis_texte("mg"), Some(Langue::Malgache));
        assert_eq!(Langue::depuis_texte("Malagasy"), Some(Langue::Malgache));
        assert_eq!(Langue::depuis_texte("français"), Some(Langue::Francais));
        assert_eq!(Langue::depuis_texte("auto"), Some(Langue::Auto));
        assert_eq!(Langue::depuis_texte("klingon"), None);
        assert_eq!(Langue::Malgache.code(), "mg");
    }

    #[test]
    fn horodatage_srt() {
        assert_eq!(super::horodatage(0), "00:00:00,000");
        assert_eq!(super::horodatage(123), "00:00:01,230");
        assert_eq!(super::horodatage(366_123), "01:01:01,230");
    }
}
