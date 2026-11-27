// Egalisation simple : deux etageres, grave et aigu.
// Formules RBJ, la reference pour ce genre de filtre.
use crate::audio::Audio;

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    /// Etagere grave : tout ce qui est sous `frequence` est remonte ou baisse.
    fn etagere_grave(frequence: f32, gain_db: f32, taux: u32) -> Self {
        Self::etagere(frequence, gain_db, taux, true)
    }

    /// Etagere aigu : tout ce qui est au-dessus de `frequence`.
    fn etagere_aigu(frequence: f32, gain_db: f32, taux: u32) -> Self {
        Self::etagere(frequence, gain_db, taux, false)
    }

    fn etagere(frequence: f32, gain_db: f32, taux: u32, grave: bool) -> Self {
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * frequence / taux as f32;
        let (sin, cos) = (w0.sin(), w0.cos());
        // S = 1 : la pente la plus douce, sans bosse avant l'etagere.
        let alpha = sin / 2.0 * std::f32::consts::SQRT_2;
        let deux_racine = 2.0 * a.sqrt() * alpha;

        let (b0, b1, b2, a0, a1, a2) = if grave {
            (
                a * ((a + 1.0) - (a - 1.0) * cos + deux_racine),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                a * ((a + 1.0) - (a - 1.0) * cos - deux_racine),
                (a + 1.0) + (a - 1.0) * cos + deux_racine,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                (a + 1.0) + (a - 1.0) * cos - deux_racine,
            )
        } else {
            (
                a * ((a + 1.0) + (a - 1.0) * cos + deux_racine),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - deux_racine),
                (a + 1.0) - (a - 1.0) * cos + deux_racine,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - deux_racine,
            )
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    fn appliquer(&self, canal: &mut [f32]) {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0, 0.0, 0.0);
        for echantillon in canal.iter_mut() {
            let x0 = *echantillon;
            let y0 = self.b0 * x0 + self.b1 * x1 + self.b2 * x2 - self.a1 * y1 - self.a2 * y2;
            x2 = x1;
            x1 = x0;
            y2 = y1;
            y1 = y0;
            *echantillon = y0;
        }
    }
}

/// Retouche le timbre : `grave_db` sous 200 Hz, `aigu_db` au-dessus de 4 kHz.
pub fn egaliser(audio: &mut Audio, grave_db: f32, aigu_db: f32) {
    if grave_db.abs() < 0.01 && aigu_db.abs() < 0.01 {
        return;
    }
    let grave = Biquad::etagere_grave(200.0, grave_db, audio.taux);
    let aigu = Biquad::etagere_aigu(4000.0, aigu_db, audio.taux);
    for canal in &mut audio.canaux {
        if grave_db.abs() >= 0.01 {
            grave.appliquer(canal);
        }
        if aigu_db.abs() >= 0.01 {
            aigu.appliquer(canal);
        }
        for valeur in canal.iter_mut() {
            *valeur = valeur.clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reponse du filtre a une frequence donnee, mesuree sur un sinus.
    fn gain_db(filtre: Biquad, frequence: f32, taux: u32) -> f32 {
        let n = taux as usize;
        let mut signal: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * frequence * i as f32 / taux as f32).sin())
            .collect();
        filtre.appliquer(&mut signal);
        // On ignore le debut, le temps que le filtre s'etablisse.
        let utile = &signal[n / 2..];
        let crete = utile.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        20.0 * crete.log10()
    }

    #[test]
    fn letagere_grave_remonte_les_basses_et_laisse_les_aigus() {
        let filtre = Biquad::etagere_grave(200.0, 6.0, 44_100);
        let bas = gain_db(filtre, 50.0, 44_100);
        let haut = gain_db(filtre, 8000.0, 44_100);
        assert!((bas - 6.0).abs() < 0.6, "a 50 Hz : {bas:.2} dB au lieu de +6");
        assert!(haut.abs() < 0.6, "a 8 kHz : {haut:.2} dB au lieu de 0");
    }

    #[test]
    fn letagere_aigu_baisse_le_haut_et_laisse_le_bas() {
        let filtre = Biquad::etagere_aigu(4000.0, -8.0, 44_100);
        let haut = gain_db(filtre, 12_000.0, 44_100);
        let bas = gain_db(filtre, 100.0, 44_100);
        assert!((haut + 8.0).abs() < 0.8, "a 12 kHz : {haut:.2} dB au lieu de -8");
        assert!(bas.abs() < 0.6, "a 100 Hz : {bas:.2} dB au lieu de 0");
    }

    #[test]
    fn sans_reglage_le_son_ne_bouge_pas() {
        let source = Audio { taux: 44_100, canaux: vec![vec![0.5; 100]] };
        let mut copie = source.clone();
        egaliser(&mut copie, 0.0, 0.0);
        assert_eq!(copie.canaux, source.canaux);
    }
}
