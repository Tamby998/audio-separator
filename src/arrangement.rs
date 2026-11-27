// Retouches d'un playback : repeter une partie, fondus, silences, coller.
// Tout travaille en echantillons ; les secondes sont converties a l'entree.
use crate::audio::Audio;

/// Une tranche de l'audio d'origine, en echantillons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub debut: usize,
    pub fin: usize,
}

impl Segment {
    pub fn longueur(&self) -> usize {
        self.fin.saturating_sub(self.debut)
    }
}

pub fn en_echantillons(secondes: f32, taux: u32) -> usize {
    (secondes.max(0.0) * taux as f32).round() as usize
}

/// Duree de fondu par defaut aux jointures : 25 ms. Assez long pour effacer
/// le clic de la coupe, assez court pour ne pas avaler une note.
pub const FONDU_DEFAUT: f32 = 0.025;

/// Recolle une suite de tranches en fondant chaque jointure.
///
/// Le fondu consomme `fondu` echantillons de chaque cote de la jointure : le
/// resultat est donc plus court de `fondu` par jointure. On utilise une paire
/// sinus/cosinus pour que la puissance reste constante pendant le croisement,
/// sinon on entend un creux a chaque reprise.
pub fn assembler(audio: &Audio, segments: &[Segment], fondu: usize) -> Audio {
    let nb_canaux = audio.canaux.len().max(1);
    let longueur_source = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);

    let tranches: Vec<Segment> = segments
        .iter()
        .map(|s| Segment {
            debut: s.debut.min(longueur_source),
            fin: s.fin.min(longueur_source),
        })
        .filter(|s| s.longueur() > 0)
        .collect();
    if tranches.is_empty() {
        return Audio { taux: audio.taux, canaux: vec![Vec::new(); nb_canaux] };
    }

    let mut canaux: Vec<Vec<f32>> = Vec::with_capacity(nb_canaux);
    for c in 0..nb_canaux {
        let source = audio.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
        let mut sortie: Vec<f32> = Vec::new();

        for (rang, tranche) in tranches.iter().enumerate() {
            let morceau = &source[tranche.debut.min(source.len())..tranche.fin.min(source.len())];
            if rang == 0 {
                sortie.extend_from_slice(morceau);
                continue;
            }
            // Longueur du croisement : jamais plus que ce que les deux cotes offrent.
            let croisement = fondu.min(sortie.len()).min(morceau.len());
            if croisement == 0 {
                sortie.extend_from_slice(morceau);
                continue;
            }
            let base = sortie.len() - croisement;
            for i in 0..croisement {
                let t = (i as f32 + 0.5) / croisement as f32;
                let angle = t * std::f32::consts::FRAC_PI_2;
                let (sortant, entrant) = (angle.cos(), angle.sin());
                sortie[base + i] = sortie[base + i] * sortant + morceau[i] * entrant;
            }
            sortie.extend_from_slice(&morceau[croisement..]);
        }
        canaux.push(sortie);
    }

    Audio { taux: audio.taux, canaux }
}

/// Repete la tranche `section` un nombre de fois donne, en place.
/// `fois` = 1 ne change rien ; `fois` = 3 fait entendre la partie trois fois.
pub fn repeter(audio: &Audio, section: Segment, fois: usize, fondu: usize) -> Audio {
    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let section = Segment {
        debut: section.debut.min(longueur),
        fin: section.fin.min(longueur),
    };
    if section.longueur() == 0 || fois <= 1 {
        return audio.clone();
    }

    let mut segments = vec![Segment { debut: 0, fin: section.fin }];
    for _ in 1..fois {
        segments.push(section);
    }
    if section.fin < longueur {
        segments.push(Segment { debut: section.fin, fin: longueur });
    }
    assembler(audio, &segments, fondu)
}

/// Ne garde qu'une tranche.
pub fn rogner(audio: &Audio, section: Segment) -> Audio {
    assembler(audio, &[section], 0)
}

/// Fondu d'entree sur les `duree` premiers echantillons.
pub fn fondu_entree(audio: &mut Audio, duree: usize) {
    for canal in &mut audio.canaux {
        let n = duree.min(canal.len());
        for i in 0..n {
            canal[i] *= (i as f32 + 0.5) / n as f32;
        }
    }
}

/// Fondu de sortie sur les `duree` derniers echantillons.
pub fn fondu_sortie(audio: &mut Audio, duree: usize) {
    for canal in &mut audio.canaux {
        let n = duree.min(canal.len());
        let base = canal.len() - n;
        for i in 0..n {
            canal[base + i] *= 1.0 - (i as f32 + 0.5) / n as f32;
        }
    }
}

/// Insere du silence a une position donnee, par exemple pour parler entre
/// deux parties.
pub fn inserer_silence(audio: &Audio, position: usize, duree: usize) -> Audio {
    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let position = position.min(longueur);
    let canaux = audio
        .canaux
        .iter()
        .map(|canal| {
            let mut sortie = Vec::with_capacity(canal.len() + duree);
            sortie.extend_from_slice(&canal[..position.min(canal.len())]);
            sortie.extend(std::iter::repeat_n(0.0, duree));
            if position < canal.len() {
                sortie.extend_from_slice(&canal[position..]);
            }
            sortie
        })
        .collect();
    Audio { taux: audio.taux, canaux }
}

/// Met deux playbacks bout a bout, avec un fondu a la jointure : le medley.
/// Le second est ramene au taux du premier si besoin.
pub fn coller(premier: &Audio, second: &Audio, fondu: usize) -> Audio {
    let second = if second.taux != premier.taux && second.taux != 0 {
        crate::audio::reechantillonner(second, premier.taux)
    } else {
        second.clone()
    };
    let nb_canaux = premier.canaux.len().max(second.canaux.len()).max(1);

    let canaux = (0..nb_canaux)
        .map(|c| {
            let a = premier.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            let b = second.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            let mut sortie = a.to_vec();
            let croisement = fondu.min(sortie.len()).min(b.len());
            if croisement == 0 {
                sortie.extend_from_slice(b);
                return sortie;
            }
            let base = sortie.len() - croisement;
            for i in 0..croisement {
                let t = (i as f32 + 0.5) / croisement as f32;
                let angle = t * std::f32::consts::FRAC_PI_2;
                sortie[base + i] = sortie[base + i] * angle.cos() + b[i] * angle.sin();
            }
            sortie.extend_from_slice(&b[croisement..]);
            sortie
        })
        .collect();
    Audio { taux: premier.taux, canaux }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rampe(n: usize) -> Audio {
        Audio {
            taux: 1000,
            canaux: vec![(0..n).map(|i| i as f32 / n as f32).collect()],
        }
    }

    #[test]
    fn repeter_allonge_de_la_bonne_duree() {
        let source = rampe(1000);
        // Section de 200 echantillons jouee 3 fois, sans fondu : +400.
        let sortie = repeter(&source, Segment { debut: 300, fin: 500 }, 3, 0);
        assert_eq!(sortie.canaux[0].len(), 1400);
        // Chaque reprise commence bien par la valeur du debut de section.
        assert!((sortie.canaux[0][500] - source.canaux[0][300]).abs() < 1e-6);
        assert!((sortie.canaux[0][700] - source.canaux[0][300]).abs() < 1e-6);
    }

    #[test]
    fn le_fondu_raccourcit_de_sa_duree_par_jointure() {
        let source = rampe(1000);
        // 3 lectures = 2 jointures ajoutees ; fondu de 10 a chacune des 3.
        let sortie = repeter(&source, Segment { debut: 300, fin: 500 }, 3, 10);
        assert_eq!(sortie.canaux[0].len(), 1400 - 3 * 10);
    }

    #[test]
    fn fois_un_ne_change_rien() {
        let source = rampe(100);
        let sortie = repeter(&source, Segment { debut: 10, fin: 20 }, 1, 5);
        assert_eq!(sortie.canaux[0], source.canaux[0]);
    }

    #[test]
    fn le_fondu_ne_cree_pas_de_saut() {
        let source = rampe(1000);
        let sortie = repeter(&source, Segment { debut: 300, fin: 500 }, 2, 40);
        // Aucun ecart brutal entre deux echantillons voisins.
        let saut_max = sortie.canaux[0]
            .windows(2)
            .map(|p| (p[1] - p[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(saut_max < 0.05, "saut trop grand : {saut_max}");
    }

    #[test]
    fn coller_additionne_les_durees() {
        let a = rampe(500);
        let b = rampe(300);
        assert_eq!(coller(&a, &b, 0).canaux[0].len(), 800);
        assert_eq!(coller(&a, &b, 20).canaux[0].len(), 780);
    }

    #[test]
    fn le_silence_sinsere_au_bon_endroit() {
        let source = rampe(100);
        let sortie = inserer_silence(&source, 50, 25);
        assert_eq!(sortie.canaux[0].len(), 125);
        assert_eq!(sortie.canaux[0][60], 0.0);
        assert!((sortie.canaux[0][75] - source.canaux[0][50]).abs() < 1e-6);
    }
}
