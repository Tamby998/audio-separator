// Separation voix / playback : pipeline MDX-Net (STFT -> reseau -> iSTFT).
use crate::audio::Audio;
use crate::moteur::modele::Fiche;
use crate::moteur::onnx::Modele;
use crate::moteur::stft::Stft;
use anyhow::{anyhow, Result};
use rustfft::num_complex::Complex32;

pub const TAUX_MODELE: u32 = 44_100;

/// Rend (piste predite par le reseau, piste obtenue par soustraction).
pub fn separer(
    audio: &Audio,
    fiche: &Fiche,
    modele: &mut Modele,
    avancement: &dyn Fn(f32),
    interrompu: &dyn Fn() -> bool,
) -> Result<(Audio, Audio)> {
    if audio.canaux.len() != 2 {
        return Err(anyhow!("deux canaux attendus"));
    }
    let stft = Stft::nouveau(fiche.n_fft, fiche.hop);
    let bloc = fiche.hop * (fiche.dim_t - 1);
    let rognage = fiche.n_fft / 2;
    if bloc <= 2 * rognage {
        return Err(anyhow!("parametres de modele incoherents"));
    }
    let utile = bloc - 2 * rognage;
    let longueur = audio.canaux[0].len();
    let nb_blocs = (longueur + utile - 1) / utile;

    // Marge de securite a gauche et a droite, comme dans l'implementation de reference.
    let rembourre: Vec<Vec<f32>> = audio
        .canaux
        .iter()
        .map(|canal| {
            let mut v = vec![0.0f32; rognage];
            v.extend_from_slice(canal);
            v.resize(rognage + nb_blocs * utile + bloc, 0.0);
            v
        })
        .collect();

    let mut predite: Vec<Vec<f32>> = vec![Vec::with_capacity(longueur); 2];

    for indice in 0..nb_blocs {
        if interrompu() {
            return Err(anyhow!("interrompu"));
        }
        let debut = indice * utile;

        // 1. Spectrogrammes des deux canaux.
        let mut spectres = Vec::with_capacity(2);
        for canal in &rembourre {
            spectres.push(stft.analyser(&canal[debut..debut + bloc])?);
        }

        // 2. Tenseur [1, 4, dim_f, dim_t] : canal majeur, puis reel/imaginaire.
        let mut entree = vec![0.0f32; 4 * fiche.dim_f * fiche.dim_t];
        for (c, trames) in spectres.iter().enumerate() {
            for t in 0..fiche.dim_t.min(trames.len()) {
                for f in 0..fiche.dim_f.min(trames[t].len()) {
                    let valeur = trames[t][f];
                    entree[((2 * c) * fiche.dim_f + f) * fiche.dim_t + t] = valeur.re;
                    entree[((2 * c + 1) * fiche.dim_f + f) * fiche.dim_t + t] = valeur.im;
                }
            }
        }

        // 3. Une passe du reseau.
        let forme = [1, 4, fiche.dim_f as i64, fiche.dim_t as i64];
        let sortie = modele.executer(forme, entree)?;
        if sortie.len() < 4 * fiche.dim_f * fiche.dim_t {
            return Err(anyhow!("sortie du modele de taille inattendue"));
        }

        // 4. Retour au son.
        let nb_bandes = stft.nb_bandes();
        for c in 0..2 {
            let mut trames = Vec::with_capacity(fiche.dim_t);
            for t in 0..fiche.dim_t {
                let mut trame = vec![Complex32::new(0.0, 0.0); nb_bandes];
                for f in 0..fiche.dim_f.min(nb_bandes) {
                    let re = sortie[((2 * c) * fiche.dim_f + f) * fiche.dim_t + t];
                    let im = sortie[((2 * c + 1) * fiche.dim_f + f) * fiche.dim_t + t];
                    trame[f] = Complex32::new(re, im);
                }
                trames.push(trame);
            }
            let onde = stft.synthetiser(&trames, bloc)?;
            predite[c].extend_from_slice(&onde[rognage..rognage + utile]);
        }

        avancement((indice + 1) as f32 / nb_blocs as f32);
    }

    // 5. Recadrage, compensation, et soustraction pour la piste restante.
    let mut restante: Vec<Vec<f32>> = vec![Vec::with_capacity(longueur); 2];
    for c in 0..2 {
        predite[c].truncate(longueur);
        predite[c].resize(longueur, 0.0);
        for i in 0..longueur {
            let p = (predite[c][i] * fiche.compensation).clamp(-1.0, 1.0);
            predite[c][i] = p;
            restante[c].push((audio.canaux[c][i] - p).clamp(-1.0, 1.0));
        }
    }

    Ok((
        Audio { taux: audio.taux, canaux: predite },
        Audio { taux: audio.taux, canaux: restante },
    ))
}
