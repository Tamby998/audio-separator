// Separation voix / playback : pipeline MDX-Net (STFT -> reseau -> iSTFT).
use crate::audio::Audio;
use crate::moteur::modele::Fiche;
use crate::moteur::onnx::Modele;
use crate::moteur::stft::Stft;
use anyhow::{anyhow, Result};
use rustfft::num_complex::Complex32;

pub const TAUX_MODELE: u32 = 44_100;

/// Part d'un bloc rejouee par le bloc suivant.
///
/// Le reseau travaille par fenetres d'environ six secondes et ce sont les bords
/// de chaque fenetre qui sortent le plus faibles. Sans recouvrement ces bords se
/// retrouvent coller a coller et la jointure s'entend. Avec un quart de
/// recouvrement et un fondu croise, chaque bord est recouvert par le centre du
/// bloc voisin. UVR utilise la meme valeur.
const RECOUVREMENT: f32 = 0.25;

/// Rend (piste predite par le reseau, piste obtenue par soustraction).
///
/// `soigne` active l'astuce de phase inversee : chaque bloc passe deux fois
/// dans le reseau, une fois tel quel et une fois tous signes inverses, puis on
/// fait la moyenne. Ce que le reseau produit vraiment change de signe avec
/// l'entree ; le bruit flou qu'il invente, non. La moyenne garde donc le signal
/// et efface une partie du bruit. Cout : deux fois le temps de calcul.
pub fn separer(
    audio: &Audio,
    fiche: &Fiche,
    modele: &mut Modele,
    soigne: bool,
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
    let recouvrement = ((utile as f32 * RECOUVREMENT) as usize).min(utile / 2);
    let avance = utile - recouvrement;

    let longueur = audio.canaux[0].len();
    if longueur == 0 {
        return Err(anyhow!("piste audio vide"));
    }
    let nb_blocs = ((longueur + avance - 1) / avance).max(1);
    let etendue = (nb_blocs - 1) * avance + utile;

    // Marge de securite a gauche et a droite, comme dans l'implementation de reference.
    let rembourre: Vec<Vec<f32>> = audio
        .canaux
        .iter()
        .map(|canal| {
            let mut v = vec![0.0f32; rognage];
            v.extend_from_slice(canal);
            v.resize(rognage + (nb_blocs - 1) * avance + bloc + rognage, 0.0);
            v
        })
        .collect();

    // Les blocs sont additionnes avec leur fondu, puis divises par la somme des
    // fondus : la normalisation reste exacte meme aux deux extremites.
    let mut somme: Vec<Vec<f32>> = vec![vec![0.0f32; etendue]; 2];
    let mut poids = vec![0.0f32; etendue];

    for indice in 0..nb_blocs {
        if interrompu() {
            return Err(anyhow!("interrompu"));
        }
        let debut = indice * avance;
        let premier = indice == 0;
        let dernier = indice + 1 == nb_blocs;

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

        // 3. Une ou deux passes du reseau.
        let forme = [1, 4, fiche.dim_f as i64, fiche.dim_t as i64];
        let sortie = if soigne {
            let inverse: Vec<f32> = entree.iter().map(|v| -v).collect();
            let droite = modele.executer(forme, entree)?;
            let gauche = modele.executer(forme, inverse)?;
            if droite.len() != gauche.len() {
                return Err(anyhow!("les deux passes du reseau ne concordent pas"));
            }
            droite
                .iter()
                .zip(gauche.iter())
                .map(|(d, g)| (d - g) * 0.5)
                .collect()
        } else {
            modele.executer(forme, entree)?
        };
        if sortie.len() < 4 * fiche.dim_f * fiche.dim_t {
            return Err(anyhow!("sortie du modele de taille inattendue"));
        }

        // 4. Retour au son, avec fondu croise sur la zone commune.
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
            for i in 0..utile {
                let fondu = fondu(i, utile, recouvrement, premier, dernier);
                somme[c][debut + i] += onde[rognage + i] * fondu;
                if c == 0 {
                    poids[debut + i] += fondu;
                }
            }
        }

        avancement((indice + 1) as f32 / nb_blocs as f32);
    }

    // 5. Normalisation, compensation, et soustraction pour la piste restante.
    let mut predite: Vec<Vec<f32>> = Vec::with_capacity(2);
    let mut restante: Vec<Vec<f32>> = Vec::with_capacity(2);
    for c in 0..2 {
        let mut p_canal = Vec::with_capacity(longueur);
        let mut r_canal = Vec::with_capacity(longueur);
        for i in 0..longueur {
            let brut = if poids[i] > 1e-6 {
                somme[c][i] / poids[i]
            } else {
                0.0
            };
            let p = (brut * fiche.compensation).clamp(-1.0, 1.0);
            p_canal.push(p);
            r_canal.push((audio.canaux[c][i] - p).clamp(-1.0, 1.0));
        }
        predite.push(p_canal);
        restante.push(r_canal);
    }

    Ok((
        Audio { taux: audio.taux, canaux: predite },
        Audio { taux: audio.taux, canaux: restante },
    ))
}

/// Poids d'un echantillon du bloc : 1 au centre, fondu en cosinus sur les bords
/// qui touchent un voisin. Les bords exterieurs du tout premier et du tout
/// dernier bloc gardent 1, personne ne venant les recouvrir.
fn fondu(i: usize, utile: usize, recouvrement: usize, premier: bool, dernier: bool) -> f32 {
    if recouvrement == 0 {
        return 1.0;
    }
    let rampe = |distance: usize| -> f32 {
        let x = distance as f32 / (recouvrement + 1) as f32;
        0.5 - 0.5 * (std::f32::consts::PI * x).cos()
    };
    let mut poids = 1.0f32;
    if !premier && i < recouvrement {
        poids = poids.min(rampe(i + 1));
    }
    if !dernier && i + recouvrement >= utile {
        poids = poids.min(rampe(utile - i));
    }
    poids
}

#[cfg(test)]
mod tests {
    use super::fondu;

    #[test]
    fn fondu_normalise_les_jointures() {
        let (utile, recouvrement) = (100usize, 25usize);
        let avance = utile - recouvrement;
        // Trois blocs qui se suivent : chaque echantillon doit recevoir un poids
        // total strictement positif, et aucun trou.
        let mut poids = vec![0.0f32; 2 * avance + utile];
        for (indice, (premier, dernier)) in
            [(true, false), (false, false), (false, true)].iter().enumerate()
        {
            for i in 0..utile {
                poids[indice * avance + i] += fondu(i, utile, recouvrement, *premier, *dernier);
            }
        }
        for (i, p) in poids.iter().enumerate() {
            assert!(*p > 0.4, "poids trop faible en {i} : {p}");
        }
        // Les bords exterieurs ne sont pas attenues.
        assert_eq!(fondu(0, utile, recouvrement, true, false), 1.0);
        assert_eq!(fondu(utile - 1, utile, recouvrement, false, true), 1.0);
        // Un bord interieur l'est.
        assert!(fondu(0, utile, recouvrement, false, false) < 0.1);
    }
}
