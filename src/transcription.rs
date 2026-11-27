// Transcrire un playback en notes (fichier MIDI).
//
// On s'appuie sur basic-pitch (Spotify), qui est en Python. Reecrire son
// decodage de notes en Rust serait long pour un resultat identique : on
// l'appelle donc comme un outil exterieur, et on le dit clairement quand il
// manque.
use crate::audio::{self, Audio};
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Taux attendu par basic-pitch. Transcrire en mono suffit et va plus vite.
const TAUX: u32 = 22_050;

/// Cherche l'outil de transcription. Rend le chemin, ou dit ou il a cherche.
pub fn outil() -> Result<PathBuf> {
    let mut essais: Vec<PathBuf> = Vec::new();

    // A cote de l'executable : target/release/hira-masina -> racine du projet.
    if let Ok(executable) = std::env::current_exe() {
        if let Some(racine) = executable.parent().and_then(|p| p.parent()).and_then(|p| p.parent())
        {
            essais.push(racine.join(".venv-midi/bin/basic-pitch"));
        }
    }
    // Depuis le dossier courant.
    essais.push(PathBuf::from(".venv-midi/bin/basic-pitch"));
    // Enfin, dans le PATH.
    if let Ok(chemins) = std::env::var("PATH") {
        for dossier in std::env::split_paths(&chemins) {
            essais.push(dossier.join("basic-pitch"));
        }
    }

    for chemin in &essais {
        if chemin.is_file() {
            return Ok(chemin.clone());
        }
    }
    Err(anyhow!(
        "basic-pitch introuvable. Installez-le avec ./scripts/installer.sh, \
         ou placez-le dans le PATH. Cherche dans : {}",
        essais
            .iter()
            .take(2)
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

pub fn disponible() -> bool {
    outil().is_ok()
}

/// Transcrit l'audio en notes et rend le chemin du fichier MIDI produit.
/// Le fichier vit dans un dossier temporaire ; a l'appelant de le supprimer.
pub fn en_notes(piste: &Audio, avancement: &dyn Fn(f32)) -> Result<PathBuf> {
    let binaire = outil()?;
    let dossier = std::env::temp_dir().join(format!("hira-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dossier).context("creation du dossier de travail")?;

    // basic-pitch lit un fichier : on lui ecrit un WAV mono allege.
    let mono = en_mono(piste);
    let entree = dossier.join("source.wav");
    audio::ecrire_wav(&entree, &mono)?;
    avancement(0.2);

    let sortie = Command::new(&binaire)
        .arg(&dossier)
        .arg(&entree)
        .arg("--save-midi")
        .output()
        .with_context(|| format!("execution de {}", binaire.display()))?;
    avancement(0.9);

    if !sortie.status.success() {
        let erreur = String::from_utf8_lossy(&sortie.stderr);
        let derniere = erreur.lines().last().unwrap_or("raison inconnue");
        return Err(anyhow!("la transcription a echoue : {derniere}"));
    }

    // basic-pitch nomme sa sortie <nom>_basic_pitch.mid
    let midi = dossier.join("source_basic_pitch.mid");
    if !midi.is_file() {
        return Err(anyhow!(
            "la transcription n'a produit aucun fichier de notes dans {}",
            dossier.display()
        ));
    }
    std::fs::remove_file(&entree).ok();
    avancement(1.0);
    Ok(midi)
}

fn en_mono(piste: &Audio) -> Audio {
    let reduit = audio::reechantillonner(piste, TAUX);
    let longueur = reduit.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let nb = reduit.canaux.len().max(1) as f32;
    let canal = (0..longueur)
        .map(|i| {
            reduit
                .canaux
                .iter()
                .map(|c| c.get(i).copied().unwrap_or(0.0))
                .sum::<f32>()
                / nb
        })
        .collect();
    Audio { taux: TAUX, canaux: vec![canal] }
}

/// Chaine complete : playback -> notes -> rejoue sur l'instrument choisi.
pub fn rejouer_sur(
    piste: &Audio,
    instrument: &crate::rejouer::Instrument,
    banque: &Path,
    avancement: &dyn Fn(f32),
) -> Result<Audio> {
    // La transcription prend environ la moitie du temps total.
    let midi = en_notes(piste, &|f| avancement(f * 0.5))?;
    let resultat = crate::rejouer::rendre(
        &midi,
        banque,
        instrument,
        piste.taux,
        &|f| avancement(0.5 + f * 0.5),
    );
    std::fs::remove_file(&midi).ok();
    resultat
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_mono_garde_la_duree() {
        let taux = 44_100;
        let n = taux as usize;
        let piste = Audio {
            taux,
            canaux: vec![vec![0.2; n], vec![0.4; n]],
        };
        let mono = en_mono(&piste);
        assert_eq!(mono.taux, TAUX);
        assert_eq!(mono.canaux.len(), 1);
        let attendu = TAUX as usize;
        assert!(
            (mono.canaux[0].len() as isize - attendu as isize).abs() < 64,
            "duree {} au lieu de {attendu}",
            mono.canaux[0].len()
        );
        // Moyenne des deux canaux.
        assert!((mono.canaux[0][TAUX as usize / 2] - 0.3).abs() < 0.01);
    }

    /// L'outil peut manquer : le message doit dire ou chercher, pas juste
    /// "echec".
    #[test]
    fn labsence_de_loutil_est_expliquee() {
        if disponible() {
            return;
        }
        let message = format!("{:#}", outil().unwrap_err());
        assert!(message.contains("basic-pitch"), "{message}");
        assert!(message.contains("installer"), "{message}");
    }
}
