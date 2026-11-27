// Enchainement complet : modele -> lecture -> separation -> fichiers WAV.
pub mod modele;
mod onnx;
mod separation;
mod stft;

use crate::audio;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub enum Progression {
    Etape(String),
    Avancement(f32),
    Termine(Vec<PathBuf>),
    Erreur(String),
}

pub struct Demande {
    pub entree: PathBuf,
    pub dossier_sortie: PathBuf,
}

pub fn executer(
    demande: &Demande,
    rapport: &dyn Fn(Progression),
    interrompu: &dyn Fn() -> bool,
) -> Result<Vec<PathBuf>> {
    let fiche = &modele::INSTRUMENTAL;

    // 1. Modele : present ou a telecharger une seule fois.
    if !modele::est_installe(fiche) {
        rapport(Progression::Etape(format!(
            "Telechargement du modele {} (64 Mo, une seule fois)",
            fiche.nom
        )));
    } else {
        rapport(Progression::Etape("Chargement du modele".into()));
    }
    let chemin_modele = modele::installer(fiche, &|fraction| {
        rapport(Progression::Avancement(fraction));
    })?;
    if interrompu() {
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
        "Separation des pistes ({:.0} s de musique)",
        entree.duree_secondes()
    )));
    let (playback, voix) = separation::separer(
        &entree,
        fiche,
        &mut reseau,
        &|fraction| rapport(Progression::Avancement(fraction)),
        interrompu,
    )?;
    if interrompu() {
        return Ok(Vec::new());
    }

    // 4. Ecriture, au taux du fichier d'origine.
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
    for (etiquette, piste) in [(fiche.piste_predite, playback), (fiche.piste_restante, voix)] {
        let piste = if taux_origine != piste.taux {
            audio::reechantillonner(&piste, taux_origine)
        } else {
            piste
        };
        let chemin = dossier.join(format!("{etiquette}.wav"));
        audio::ecrire_wav(&chemin, &piste)?;
        produits.push(chemin);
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
