// Vitesse et tonalite, par la bibliotheque Signalsmith Stretch.
//
// Les deux reglages sont independants : on peut ralentir sans descendre la
// tonalite, ou monter de deux demi-tons sans accelerer.
use crate::audio::Audio;
use anyhow::{anyhow, Result};
use signalsmith_stretch::Stretch;

/// `vitesse` : 1.0 ne change rien, 0.9 ralentit de 10 %, 1.1 accelere de 10 %.
/// `demi_tons` : 0 ne change rien, +2 monte de deux demi-tons, -1 descend d'un.
pub fn transformer(audio: &Audio, vitesse: f32, demi_tons: f32) -> Result<Audio> {
    if !(0.25..=4.0).contains(&vitesse) {
        return Err(anyhow!("vitesse hors des limites raisonnables (0,25 a 4)"));
    }
    if !(-12.0..=12.0).contains(&demi_tons) {
        return Err(anyhow!("tonalite hors des limites raisonnables (-12 a +12)"));
    }
    if (vitesse - 1.0).abs() < 1e-4 && demi_tons.abs() < 1e-4 {
        return Ok(audio.clone());
    }

    let nb_canaux = audio.canaux.len().max(1);
    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    if longueur == 0 {
        return Ok(audio.clone());
    }
    let longueur_sortie = ((longueur as f64) / vitesse as f64).round() as usize;

    // Signalsmith travaille en entrelace.
    let mut entree = vec![0.0f32; longueur * nb_canaux];
    for c in 0..nb_canaux {
        let canal = audio.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
        for n in 0..longueur {
            entree[n * nb_canaux + c] = canal.get(n).copied().unwrap_or(0.0);
        }
    }

    let mut etireur = Stretch::preset_default(nb_canaux as u32, audio.taux);
    if demi_tons.abs() > 1e-4 {
        // La limite de tonalite garde les aigus naturels quand on transpose :
        // au-dela de 8 kHz le spectre n'est plus deplace.
        etireur.set_transpose_factor_semitones(demi_tons, Some(8000.0 / audio.taux as f32));
    }

    let mut sortie = vec![0.0f32; longueur_sortie * nb_canaux];
    // exact() traite tout le tampon d'un coup et compense sa propre latence.
    if !etireur.exact(&entree, &mut sortie) {
        return Err(anyhow!("l'etirement a echoue"));
    }

    let canaux = (0..nb_canaux)
        .map(|c| {
            (0..longueur_sortie)
                .map(|n| sortie[n * nb_canaux + c].clamp(-1.0, 1.0))
                .collect()
        })
        .collect();
    Ok(Audio { taux: audio.taux, canaux })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un la 440 Hz, un quart de seconde.
    fn sinus(frequence: f32, taux: u32, duree: f32) -> Audio {
        let n = (taux as f32 * duree) as usize;
        let canal: Vec<f32> = (0..n)
            .map(|i| {
                (i as f32 / taux as f32 * frequence * std::f32::consts::TAU).sin() * 0.5
            })
            .collect();
        Audio { taux, canaux: vec![canal.clone(), canal] }
    }

    #[test]
    fn ralentir_allonge_la_duree() {
        let source = sinus(440.0, 44_100, 1.0);
        let sortie = transformer(&source, 0.5, 0.0).unwrap();
        let attendu = source.canaux[0].len() * 2;
        let ecart = (sortie.canaux[0].len() as isize - attendu as isize).abs();
        assert!(ecart < 64, "duree inattendue : {} au lieu de {attendu}", sortie.canaux[0].len());
    }

    #[test]
    fn transposer_garde_la_duree() {
        let source = sinus(440.0, 44_100, 1.0);
        let sortie = transformer(&source, 1.0, 2.0).unwrap();
        assert_eq!(sortie.canaux[0].len(), source.canaux[0].len());
    }

    #[test]
    fn sans_changement_on_rend_la_source_telle_quelle() {
        let source = sinus(440.0, 44_100, 0.1);
        let sortie = transformer(&source, 1.0, 0.0).unwrap();
        assert_eq!(sortie.canaux[0], source.canaux[0]);
    }

    #[test]
    fn les_reglages_absurdes_sont_refuses() {
        let source = sinus(440.0, 44_100, 0.1);
        assert!(transformer(&source, 0.0, 0.0).is_err());
        assert!(transformer(&source, 1.0, 40.0).is_err());
    }
}
