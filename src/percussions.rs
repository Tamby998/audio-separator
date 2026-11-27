// Separe ce qui tient (accords, voix, nappes) de ce qui frappe (batterie).
//
// Methode de Fitzgerald : sur le spectrogramme, un son tenu forme une ligne
// horizontale (stable dans le temps) et un coup de batterie une ligne verticale
// (large en frequence, bref). Un filtre median le long du temps garde donc
// l'harmonique, un filtre median le long des frequences garde le percussif.
// Aucun reseau de neurones la-dedans, juste deux medianes.
use crate::audio::Audio;
use crate::moteur::stft::Stft;
use anyhow::Result;

const N_FFT: usize = 2048;
const SAUT: usize = 1024;
/// Largeur de la mediane le long du temps. 31 trames font environ 0,72 s : il
/// faut depasser la duree d'un temps (0,46 s a 129 bpm), sinon la batterie
/// passe pour un son tenu et la separation ne fait presque rien.
const NOYAU_TEMPS: usize = 31;
/// Largeur de la mediane le long des frequences.
const NOYAU_BANDES: usize = 17;
/// Durete du masque. A 2 le partage est mou ; a 4 chaque case va plus
/// franchement d'un cote ou de l'autre.
const DURETE: i32 = 4;

/// Rend (harmonique, percussif). `force` entre 0 et 1 regle la nettete du
/// partage : 0 ne separe rien, 1 tranche net.
pub fn separer(
    audio: &Audio,
    force: f32,
    avancement: &dyn Fn(f32),
    interrompu: &dyn Fn() -> bool,
) -> Result<(Audio, Audio)> {
    let force = force.clamp(0.0, 1.0);
    let stft = Stft::nouveau(N_FFT, SAUT);
    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let nb_canaux = audio.canaux.len().max(1);

    let mut harmonique = Vec::with_capacity(nb_canaux);
    let mut percussif = Vec::with_capacity(nb_canaux);

    for (indice, canal) in audio.canaux.iter().enumerate() {
        if interrompu() {
            return Err(anyhow::anyhow!("interrompu"));
        }
        let base = indice as f32 / nb_canaux as f32;
        let pas = 1.0 / nb_canaux as f32;

        let mut trames = stft.analyser(canal)?;
        let nb_trames = trames.len();
        let nb_bandes = trames.first().map(|t| t.len()).unwrap_or(0);
        if nb_trames == 0 || nb_bandes == 0 {
            harmonique.push(Vec::new());
            percussif.push(Vec::new());
            continue;
        }

        // Modules, ranges par trame.
        let modules: Vec<Vec<f32>> = trames
            .iter()
            .map(|trame| trame.iter().map(|v| v.norm()).collect())
            .collect();
        avancement(base + pas * 0.25);

        // Median le long du temps, pour chaque bande : ce qui tient.
        let tenu = median_temps(&modules, nb_trames, nb_bandes);
        avancement(base + pas * 0.55);
        if interrompu() {
            return Err(anyhow::anyhow!("interrompu"));
        }

        // Median le long des frequences, pour chaque trame : ce qui frappe.
        let frappe = median_frequences(&modules, nb_bandes);
        avancement(base + pas * 0.8);

        // Masque doux : la part de chaque case qui revient a l'harmonique.
        let mut trames_percussif = trames.clone();
        for t in 0..nb_trames {
            for f in 0..nb_bandes {
                let h = tenu[t][f].powi(DURETE);
                let p = frappe[t][f].powi(DURETE);
                let total = h + p;
                let part = if total > 1e-20 { h / total } else { 0.5 };
                // `force` fait glisser du masque neutre (0,5 partout) vers le
                // masque tranche.
                let part = 0.5 + (part - 0.5) * force;
                trames[t][f] *= part;
                trames_percussif[t][f] *= 1.0 - part;
            }
        }
        avancement(base + pas * 0.95);

        harmonique.push(stft.synthetiser(&trames, longueur)?);
        percussif.push(stft.synthetiser(&trames_percussif, longueur)?);
        avancement(base + pas);
    }

    Ok((
        Audio { taux: audio.taux, canaux: harmonique },
        Audio { taux: audio.taux, canaux: percussif },
    ))
}

/// Pour chaque bande, la mediane glissante le long du temps.
fn median_temps(modules: &[Vec<f32>], nb_trames: usize, nb_bandes: usize) -> Vec<Vec<f32>> {
    let demi = NOYAU_TEMPS / 2;
    let mut sortie = vec![vec![0.0f32; nb_bandes]; nb_trames];
    let mut fenetre = [0.0f32; NOYAU_TEMPS];
    for f in 0..nb_bandes {
        for t in 0..nb_trames {
            for (k, place) in fenetre.iter_mut().enumerate() {
                // Les bords sont prolonges par la valeur la plus proche.
                let indice = (t + k).saturating_sub(demi).min(nb_trames - 1);
                *place = modules[indice][f];
            }
            fenetre.sort_unstable_by(f32::total_cmp);
            sortie[t][f] = fenetre[demi];
        }
    }
    sortie
}

/// Pour chaque trame, la mediane glissante le long des frequences.
fn median_frequences(modules: &[Vec<f32>], nb_bandes: usize) -> Vec<Vec<f32>> {
    let demi = NOYAU_BANDES / 2;
    let mut fenetre = [0.0f32; NOYAU_BANDES];
    modules
        .iter()
        .map(|trame| {
            let mut ligne = vec![0.0f32; nb_bandes];
            for f in 0..nb_bandes {
                for (k, place) in fenetre.iter_mut().enumerate() {
                    let indice = (f + k).saturating_sub(demi).min(nb_bandes - 1);
                    *place = trame[indice];
                }
                fenetre.sort_unstable_by(f32::total_cmp);
                ligne[f] = fenetre[demi];
            }
            ligne
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn niveau_db(x: &[f32]) -> f32 {
        if x.is_empty() {
            return -200.0;
        }
        let energie: f64 = x.iter().map(|v| (*v as f64) * (*v as f64)).sum();
        10.0 * ((energie / x.len() as f64) + 1e-20).log10() as f32
    }

    /// Un sinus tenu plus des clics : l'harmonique doit garder le sinus et le
    /// percussif doit garder les clics.
    #[test]
    fn le_sinus_va_a_lharmonique_et_les_clics_au_percussif() {
        let taux = 44_100;
        let n = taux as usize * 4;
        let mut melange = vec![0.0f32; n];
        for (i, v) in melange.iter_mut().enumerate() {
            *v = (std::f32::consts::TAU * 440.0 * i as f32 / taux as f32).sin() * 0.3;
        }
        // Un clic large bande toutes les demi-secondes.
        let mut i = taux as usize / 4;
        while i < n {
            for k in 0..64 {
                if i + k < n {
                    let decroissance = 1.0 - k as f32 / 64.0;
                    melange[i + k] += 0.6 * decroissance * if k % 2 == 0 { 1.0 } else { -1.0 };
                }
            }
            i += taux as usize / 2;
        }

        let source = Audio { taux, canaux: vec![melange] };
        let (harmonique, percussif) =
            separer(&source, 1.0, &|_| {}, &|| false).expect("separation");

        let debut = taux as usize / 4;
        let calme = debut + taux as usize / 4;

        // Les clics doivent se retrouver dans le percussif : celui-ci est bien
        // plus fort au moment du clic qu'entre deux clics.
        let p_clic = niveau_db(&percussif.canaux[0][debut..debut + 256]);
        let p_calme = niveau_db(&percussif.canaux[0][calme..calme + 256]);
        assert!(
            p_clic > p_calme + 10.0,
            "percussif : {p_clic:.1} dB au clic contre {p_calme:.1} dB au calme"
        );

        // Le sinus tenu doit aller a l'harmonique : entre deux clics, celui-ci
        // domine largement. (Au moment meme du clic, le sinus joue toujours,
        // donc l'harmonique y est fort aussi : ce n'est pas un defaut.)
        let zone = calme..calme + 4096;
        let p = niveau_db(&percussif.canaux[0][zone.clone()]);
        let h = niveau_db(&harmonique.canaux[0][zone]);
        assert!(h > p + 6.0, "entre deux clics : harmonique {h:.1} dB, percussif {p:.1} dB");
    }

    #[test]
    fn a_force_nulle_les_deux_moities_redonnent_la_source() {
        let taux = 44_100;
        let n = taux as usize;
        let signal: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * 300.0 * i as f32 / taux as f32).sin() * 0.4)
            .collect();
        let source = Audio { taux, canaux: vec![signal.clone()] };
        let (h, p) = separer(&source, 0.0, &|_| {}, &|| false).expect("separation");
        let ecart: Vec<f32> = (0..n)
            .map(|i| signal[i] - (h.canaux[0][i] + p.canaux[0][i]))
            .collect();
        // Loin des bords, la somme doit redonner le signal.
        let milieu = &ecart[n / 4..3 * n / 4];
        assert!(niveau_db(milieu) < -60.0, "residu {:.1} dB", niveau_db(milieu));
    }
}
