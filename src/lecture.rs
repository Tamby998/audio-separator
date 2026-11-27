// Lecture audio pour l'editeur : ecouter avant de couper.
//
// Le flux cpal vit dans son propre fil, ce qui evite d'imposer Send a
// l'interface. Tout le dialogue passe par des atomiques partages.
use crate::audio::Audio;
use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

struct Etat {
    /// Echantillons entrelaces, au taux et au nombre de canaux du peripherique.
    donnees: Vec<f32>,
    canaux: usize,
    taux: u32,
    /// Position de lecture, en trames (et non en echantillons entrelaces).
    position: AtomicUsize,
    jouer: AtomicBool,
    /// Bornes de la boucle, en trames. fin = 0 signifie : pas de boucle.
    boucle_debut: AtomicUsize,
    boucle_fin: AtomicUsize,
    /// Mis a vrai pour fermer le fil audio.
    fermer: AtomicBool,
}

impl Etat {
    fn nb_trames(&self) -> usize {
        if self.canaux == 0 {
            0
        } else {
            self.donnees.len() / self.canaux
        }
    }
}

pub struct Lecteur {
    etat: Arc<Etat>,
}

impl Lecteur {
    pub fn ouvrir(audio: &Audio) -> Result<Self> {
        let hote = cpal::default_host();
        let peripherique = hote
            .default_output_device()
            .ok_or_else(|| anyhow!("aucune sortie audio trouvee"))?;
        let reglage = peripherique
            .default_output_config()
            .context("reglage de la sortie audio")?;
        let taux_peripherique = reglage.sample_rate();
        let canaux = reglage.channels() as usize;

        // On ramene une seule fois la copie d'ecoute au taux du peripherique.
        let source = if audio.taux != taux_peripherique && audio.taux != 0 {
            crate::audio::reechantillonner(audio, taux_peripherique)
        } else {
            audio.clone()
        };
        let longueur = source.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
        let mut donnees = vec![0.0f32; longueur * canaux];
        for n in 0..longueur {
            for c in 0..canaux {
                // Mono duplique sur toutes les sorties, stereo replie si besoin.
                let indice = if source.canaux.len() == 1 { 0 } else { c % source.canaux.len() };
                donnees[n * canaux + c] = source
                    .canaux
                    .get(indice)
                    .and_then(|v| v.get(n))
                    .copied()
                    .unwrap_or(0.0);
            }
        }

        let etat = Arc::new(Etat {
            donnees,
            canaux,
            taux: taux_peripherique,
            position: AtomicUsize::new(0),
            jouer: AtomicBool::new(false),
            boucle_debut: AtomicUsize::new(0),
            boucle_fin: AtomicUsize::new(0),
            fermer: AtomicBool::new(false),
        });

        let format = reglage.sample_format();
        let config: cpal::StreamConfig = reglage.into();
        let partage = etat.clone();
        let (pret, attente) = std::sync::mpsc::channel::<Result<()>>();

        std::thread::Builder::new()
            .name("lecture".into())
            .spawn(move || {
                let flux = construire(&peripherique, config, format, partage.clone());
                match flux {
                    Ok(flux) => {
                        if let Err(e) = flux.play() {
                            let _ = pret.send(Err(anyhow!("demarrage de la sortie audio : {e}")));
                            return;
                        }
                        let _ = pret.send(Ok(()));
                        // Le flux doit rester en vie : on garde ce fil endormi.
                        while !partage.fermer.load(Ordering::Relaxed) {
                            std::thread::park_timeout(std::time::Duration::from_millis(100));
                        }
                    }
                    Err(e) => {
                        let _ = pret.send(Err(e));
                    }
                }
            })
            .context("creation du fil de lecture")?;

        attente
            .recv()
            .context("ouverture de la sortie audio")?
            .map_err(|e| anyhow!("{e:#}"))?;

        Ok(Self { etat })
    }

    fn en_trames(&self, secondes: f32) -> usize {
        (secondes.max(0.0) * self.etat.taux as f32).round() as usize
    }

    pub fn jouer_depuis(&self, secondes: f32) {
        self.etat.boucle_fin.store(0, Ordering::Relaxed);
        self.etat
            .position
            .store(self.en_trames(secondes).min(self.etat.nb_trames()), Ordering::Relaxed);
        self.etat.jouer.store(true, Ordering::Relaxed);
    }

    /// Joue une section en boucle : c'est comme ca qu'on juge une reprise.
    pub fn boucler(&self, debut: f32, fin: f32) {
        let (d, f) = (self.en_trames(debut), self.en_trames(fin));
        if f <= d {
            return;
        }
        self.etat.boucle_debut.store(d, Ordering::Relaxed);
        self.etat.boucle_fin.store(f.min(self.etat.nb_trames()), Ordering::Relaxed);
        self.etat.position.store(d, Ordering::Relaxed);
        self.etat.jouer.store(true, Ordering::Relaxed);
    }

    pub fn arreter(&self) {
        self.etat.jouer.store(false, Ordering::Relaxed);
    }

    pub fn en_lecture(&self) -> bool {
        self.etat.jouer.load(Ordering::Relaxed)
    }

    /// Position actuelle, en secondes du fichier d'origine.
    pub fn position_secondes(&self) -> f32 {
        let trames = self.etat.position.load(Ordering::Relaxed);
        trames as f32 / self.etat.taux as f32
    }
}

impl Drop for Lecteur {
    fn drop(&mut self) {
        self.etat.jouer.store(false, Ordering::Relaxed);
        self.etat.fermer.store(true, Ordering::Relaxed);
    }
}

fn construire(
    peripherique: &cpal::Device,
    config: cpal::StreamConfig,
    format: cpal::SampleFormat,
    etat: Arc<Etat>,
) -> Result<cpal::Stream> {
    let erreur = |e| eprintln!("sortie audio : {e}");
    let flux = match format {
        cpal::SampleFormat::F32 => peripherique.build_output_stream(
            config.clone(),
            move |tampon: &mut [f32], _: &cpal::OutputCallbackInfo| {
                remplir(&etat, tampon, |v| v);
            },
            erreur,
            None,
        ),
        cpal::SampleFormat::I16 => peripherique.build_output_stream(
            config,
            move |tampon: &mut [i16], _: &cpal::OutputCallbackInfo| {
                remplir(&etat, tampon, |v| (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
            },
            erreur,
            None,
        ),
        autre => return Err(anyhow!("format de sortie audio non gere : {autre:?}")),
    };
    flux.context("ouverture du flux audio")
}

/// Appelee par le pilote audio : doit etre courte et ne rien allouer.
fn remplir<T: Copy>(etat: &Etat, tampon: &mut [T], convertir: impl Fn(f32) -> T) {
    let silence = convertir(0.0);
    if !etat.jouer.load(Ordering::Relaxed) {
        tampon.fill(silence);
        return;
    }

    let nb_trames = etat.nb_trames();
    let fin_boucle = etat.boucle_fin.load(Ordering::Relaxed);
    let debut_boucle = etat.boucle_debut.load(Ordering::Relaxed);
    let mut position = etat.position.load(Ordering::Relaxed);

    for trame in tampon.chunks_mut(etat.canaux) {
        if fin_boucle > debut_boucle && position >= fin_boucle {
            position = debut_boucle;
        }
        if position >= nb_trames {
            trame.fill(silence);
            etat.jouer.store(false, Ordering::Relaxed);
            continue;
        }
        let base = position * etat.canaux;
        for (c, sortie) in trame.iter_mut().enumerate() {
            *sortie = convertir(etat.donnees.get(base + c).copied().unwrap_or(0.0));
        }
        position += 1;
    }

    etat.position.store(position.min(nb_trames), Ordering::Relaxed);
}
