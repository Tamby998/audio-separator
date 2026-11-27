// Enchainement complet : modele -> lecture -> separation -> paroles -> fichiers.
pub mod modele;
pub mod onnx;
pub mod paroles;
mod separation;
pub mod stft;

use crate::audio;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub enum Progression {
    Etape(String),
    Avancement(f32),
    Termine(Vec<PathBuf>),
    /// L'utilisateur a demande l'arret : ce n'est pas un echec.
    Arrete,
    Erreur(String),
}

/// Format des pistes ecrites sur le disque.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// 256 kbps : six fois plus leger que le WAV, inaudible a l'oreille.
    Mp3,
    /// Sans perte, pour retoucher dans GarageBand ou pour verifier les calculs.
    Wav,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Format::Mp3 => "mp3",
            Format::Wav => "wav",
        }
    }
}

pub struct Demande {
    pub entree: PathBuf,
    pub dossier_sortie: PathBuf,
    /// Transcrire la voix isolee en texte et en sous-titres.
    pub paroles: bool,
    /// Langue du chant. Whisper se trompe souvent tout seul.
    pub langue: paroles::Langue,
    pub format: Format,
    /// Separation plus poussee : deux fois plus lente, moins d'artefacts.
    pub soigne: bool,
}

/// Rapport partage (Arc) parce que whisper.cpp exige une fermeture de duree de
/// vie 'static pour son suivi d'avancement.
pub type Rapport = Arc<dyn Fn(Progression) + Send + Sync>;
/// Drapeau d'arret : whisper.cpp le lit directement depuis son propre fil.
pub type Interruption = Arc<AtomicBool>;

pub fn executer(
    demande: &Demande,
    rapport: Rapport,
    interrompu: Interruption,
) -> Result<Vec<PathBuf>> {
    let fiche = &modele::INSTRUMENTAL;

    // 1. Modele : present ou a telecharger une seule fois.
    if !modele::est_installe(&fiche.source) {
        rapport(Progression::Etape(format!(
            "Telechargement du modele {} (64 Mo, une seule fois)",
            fiche.source.nom
        )));
    } else {
        rapport(Progression::Etape("Chargement du modele".into()));
    }
    let chemin_modele = modele::installer(&fiche.source, &|fraction| {
        rapport(Progression::Avancement(fraction));
    })?;
    if interrompu.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    let mut reseau = onnx::Modele::charger(&chemin_modele)?;

    // 2. Lecture du fichier, remis a 44,1 kHz si besoin.
    rapport(Progression::Etape("Lecture de la chanson".into()));
    rapport(Progression::Avancement(0.0));
    let original = audio::lire(&demande.entree)?;
    let taux_origine = original.taux;
    let entree = if taux_origine != separation::TAUX_MODELE {
        audio::reechantillonner(&original, separation::TAUX_MODELE)
    } else {
        original
    };

    // 3. Separation.
    rapport(Progression::Etape(format!(
        "Separation des pistes ({:.0} s de musique){}",
        entree.duree_secondes(),
        if demande.soigne { ", qualite soignee" } else { "" }
    )));
    let (mut playback, mut voix) = separation::separer(
        &entree,
        fiche,
        &mut reseau,
        demande.soigne,
        &|fraction| rapport(Progression::Avancement(fraction)),
        &|| interrompu.load(Ordering::Relaxed),
    )?;
    if interrompu.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    drop(reseau);

    // 3bis. En qualite soignee, un deuxieme modele donne une seconde estimation
    // du playback, et on garde la moyenne des deux.
    if demande.soigne {
        let second = &modele::VOCALE;
        if !modele::est_installe(&second.source) {
            rapport(Progression::Etape(format!(
                "Telechargement du modele {} (64 Mo, une seule fois)",
                second.source.nom
            )));
        } else {
            rapport(Progression::Etape("Chargement du deuxieme modele".into()));
        }
        rapport(Progression::Avancement(0.0));
        let chemin_second = modele::installer(&second.source, &|fraction| {
            rapport(Progression::Avancement(fraction));
        })?;
        if interrompu.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let mut reseau_second = onnx::Modele::charger(&chemin_second)?;

        rapport(Progression::Etape(
            "Deuxieme avis sur la separation".into(),
        ));
        rapport(Progression::Avancement(0.0));
        // Ce modele predit la voix : c'est donc sa piste restante qui est le playback.
        let (_, playback_second) = separation::separer(
            &entree,
            second,
            &mut reseau_second,
            demande.soigne,
            &|fraction| rapport(Progression::Avancement(fraction)),
            &|| interrompu.load(Ordering::Relaxed),
        )?;
        if interrompu.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        drop(reseau_second);

        for c in 0..playback.canaux.len() {
            for i in 0..playback.canaux[c].len() {
                let autre = playback_second
                    .canaux
                    .get(c)
                    .and_then(|canal| canal.get(i))
                    .copied()
                    .unwrap_or(playback.canaux[c][i]);
                let moyenne = (0.5 * (playback.canaux[c][i] + autre)).clamp(-1.0, 1.0);
                playback.canaux[c][i] = moyenne;
                voix.canaux[c][i] = (entree.canaux[c][i] - moyenne).clamp(-1.0, 1.0);
            }
        }
    }

    // 4. Ecriture des pistes, au taux du fichier d'origine.
    rapport(Progression::Etape("Ecriture des pistes".into()));
    let nom = demande
        .entree
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "chanson".into());
    let dossier = demande.dossier_sortie.join(&nom);
    std::fs::create_dir_all(&dossier)
        .with_context(|| format!("creation de {}", dossier.display()))?;

    let mut produits = Vec::new();
    for (etiquette, piste) in [
        (fiche.piste_predite, &playback),
        (fiche.piste_restante, &voix),
    ] {
        let piste = if taux_origine != piste.taux {
            audio::reechantillonner(piste, taux_origine)
        } else {
            piste.clone()
        };
        let chemin = dossier.join(format!("{etiquette}.{}", demande.format.extension()));
        match demande.format {
            Format::Mp3 => audio::ecrire_mp3(&chemin, &piste)?,
            Format::Wav => audio::ecrire_wav(&chemin, &piste)?,
        }
        produits.push(chemin);
    }

    // 5. Paroles, lues sur la voix isolee : bien plus net que sur le melange.
    if demande.paroles {
        if !modele::est_installe(&modele::PAROLES) {
            rapport(Progression::Etape(format!(
                "Telechargement du modele {} (574 Mo, une seule fois)",
                modele::PAROLES.nom
            )));
        } else {
            rapport(Progression::Etape("Chargement du modele de paroles".into()));
        }
        rapport(Progression::Avancement(0.0));
        let chemin_paroles = modele::installer(&modele::PAROLES, &|fraction| {
            rapport(Progression::Avancement(fraction));
        })?;
        if interrompu.load(Ordering::Relaxed) {
            return Ok(produits);
        }

        rapport(Progression::Etape("Transcription des paroles".into()));
        rapport(Progression::Avancement(0.0));
        let suivi = rapport.clone();
        let transcrit = paroles::transcrire(
            &voix,
            &chemin_paroles,
            demande.langue,
            Arc::new(move |fraction| suivi(Progression::Avancement(fraction))),
            interrompu.clone(),
        )?;

        if transcrit.nb_lignes > 0 {
            let fichier_texte = dossier.join("paroles.txt");
            std::fs::write(&fichier_texte, &transcrit.texte)
                .with_context(|| format!("ecriture de {}", fichier_texte.display()))?;
            produits.push(fichier_texte);

            let fichier_srt = dossier.join("paroles.srt");
            std::fs::write(&fichier_srt, &transcrit.srt)
                .with_context(|| format!("ecriture de {}", fichier_srt.display()))?;
            produits.push(fichier_srt);

            rapport(Progression::Etape(format!(
                "Paroles reconnues : {} lignes, langue {}",
                transcrit.nb_lignes, transcrit.langue
            )));
        } else {
            rapport(Progression::Etape(
                "Aucune parole reconnue. Essayez de choisir la langue du chant.".into(),
            ));
        }
    }

    Ok(produits)
}

/// Ouvre un dossier dans le Finder (ou l'explorateur du systeme).
pub fn reveler(chemin: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(chemin).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(chemin).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(chemin).spawn();
}
