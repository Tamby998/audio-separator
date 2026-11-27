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

pub fn transcrire(
    voix: &Audio,
    chemin_modele: &Path,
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
    // "auto" : la langue est reconnue sur les 30 premieres secondes.
    parametres.set_language(Some("auto"));
    parametres.set_translate(false);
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
        texte.push_str(&ligne);
        texte.push('\n');
        srt.push_str(&format!(
            "{nb_lignes}\n{} --> {}\n{ligne}\n\n",
            horodatage(segment.start_timestamp()),
            horodatage(segment.end_timestamp())
        ));
    }

    Ok(Paroles { texte, srt, langue, nb_lignes })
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
    #[test]
    fn horodatage_srt() {
        assert_eq!(super::horodatage(0), "00:00:00,000");
        assert_eq!(super::horodatage(123), "00:00:01,230");
        assert_eq!(super::horodatage(366_123), "01:01:01,230");
    }
}
