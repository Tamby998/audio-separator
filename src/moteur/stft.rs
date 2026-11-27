// Transformee de Fourier a court terme, compatible avec torch.stft(center=True).
use anyhow::{anyhow, Result};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex32;
use std::f32::consts::PI;
use std::sync::Arc;

pub struct Stft {
    pub n_fft: usize,
    pub hop: usize,
    fenetre: Vec<f32>,
    avant: Arc<dyn RealToComplex<f32>>,
    arriere: Arc<dyn ComplexToReal<f32>>,
}

impl Stft {
    pub fn nouveau(n_fft: usize, hop: usize) -> Self {
        let mut planificateur = RealFftPlanner::<f32>::new();
        let fenetre = (0..n_fft)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n_fft as f32).cos())
            .collect();
        Self {
            n_fft,
            hop,
            fenetre,
            avant: planificateur.plan_fft_forward(n_fft),
            arriere: planificateur.plan_fft_inverse(n_fft),
        }
    }

    pub fn nb_bandes(&self) -> usize {
        self.n_fft / 2 + 1
    }

    pub fn nb_trames(&self, longueur: usize) -> usize {
        1 + longueur / self.hop
    }

    /// Spectrogramme complexe : nb_trames x nb_bandes.
    pub fn analyser(&self, signal: &[f32]) -> Result<Vec<Vec<Complex32>>> {
        let marge = self.n_fft / 2;
        let nb_trames = self.nb_trames(signal.len());
        let mut tampon_entree = vec![0.0f32; self.n_fft];
        let mut trames = Vec::with_capacity(nb_trames);

        for t in 0..nb_trames {
            let debut = t as isize * self.hop as isize - marge as isize;
            for (i, case) in tampon_entree.iter_mut().enumerate() {
                *case = echantillon_reflechi(signal, debut + i as isize) * self.fenetre[i];
            }
            let mut sortie = self.avant.make_output_vec();
            self.avant
                .process(&mut tampon_entree, &mut sortie)
                .map_err(|e| anyhow!("STFT : {e}"))?;
            trames.push(sortie);
        }
        Ok(trames)
    }

    /// Reconstruction par recouvrement-addition, normalisee par la fenetre au carre.
    pub fn synthetiser(&self, trames: &[Vec<Complex32>], longueur: usize) -> Result<Vec<f32>> {
        let marge = self.n_fft / 2;
        let total = longueur + 2 * marge + self.n_fft;
        let mut somme = vec![0.0f32; total];
        let mut poids = vec![0.0f32; total];
        let echelle = 1.0 / self.n_fft as f32;

        let mut spectre = self.arriere.make_input_vec();
        let mut bloc = self.arriere.make_output_vec();

        for (t, trame) in trames.iter().enumerate() {
            for (i, case) in spectre.iter_mut().enumerate() {
                *case = trame.get(i).copied().unwrap_or(Complex32::new(0.0, 0.0));
            }
            // realfft exige une partie imaginaire nulle en continu et a Nyquist.
            spectre[0].im = 0.0;
            if let Some(dernier) = spectre.last_mut() {
                dernier.im = 0.0;
            }
            self.arriere
                .process(&mut spectre, &mut bloc)
                .map_err(|e| anyhow!("iSTFT : {e}"))?;

            let depart = t * self.hop;
            for i in 0..self.n_fft {
                let f = self.fenetre[i];
                somme[depart + i] += bloc[i] * echelle * f;
                poids[depart + i] += f * f;
            }
        }

        let mut signal = Vec::with_capacity(longueur);
        for i in 0..longueur {
            let p = poids[i + marge];
            signal.push(if p > 1e-8 { somme[i + marge] / p } else { 0.0 });
        }
        Ok(signal)
    }
}

/// Lecture avec repliement aux bords (equivalent de pad_mode="reflect").
fn echantillon_reflechi(signal: &[f32], indice: isize) -> f32 {
    if signal.is_empty() {
        return 0.0;
    }
    let n = signal.len() as isize;
    let mut i = indice;
    if n == 1 {
        return signal[0];
    }
    let periode = 2 * (n - 1);
    i = i.rem_euclid(periode);
    if i >= n {
        i = periode - i;
    }
    signal[i as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Analyser puis synthetiser doit redonner le signal de depart.
    #[test]
    fn aller_retour_fidele() {
        let (n_fft, hop) = (1024, 256);
        let stft = Stft::nouveau(n_fft, hop);
        let signal: Vec<f32> = (0..hop * 40)
            .map(|i| {
                let t = i as f32;
                0.4 * (t * 0.031).sin() + 0.25 * (t * 0.17).sin()
            })
            .collect();

        let trames = stft.analyser(&signal).unwrap();
        assert_eq!(trames.len(), stft.nb_trames(signal.len()));
        assert_eq!(trames[0].len(), stft.nb_bandes());

        let reconstruit = stft.synthetiser(&trames, signal.len()).unwrap();
        assert_eq!(reconstruit.len(), signal.len());

        // Les bords dependent du rembourrage : on compare la partie centrale.
        let marge = n_fft;
        let ecart = signal[marge..signal.len() - marge]
            .iter()
            .zip(&reconstruit[marge..signal.len() - marge])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(ecart < 1e-3, "ecart maximal trop grand : {ecart}");
    }
}
