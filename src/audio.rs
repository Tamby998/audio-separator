// Lecture de n'importe quel fichier audio (mp3, wav, m4a, flac...) et ecriture WAV.
use anyhow::{anyhow, Context, Result};
use std::fs::File;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Audio en canaux separes, echantillons en f32 entre -1.0 et 1.0.
#[derive(Clone, Default)]
pub struct Audio {
    pub taux: u32,
    pub canaux: Vec<Vec<f32>>,
}

impl Audio {
    pub fn duree_secondes(&self) -> f32 {
        let n = self.canaux.first().map(|c| c.len()).unwrap_or(0);
        if self.taux == 0 {
            return 0.0;
        }
        n as f32 / self.taux as f32
    }

    /// Force la stereo : mono duplique, surround replie sur les deux premiers canaux.
    pub fn en_stereo(mut self) -> Self {
        match self.canaux.len() {
            0 => self,
            1 => {
                let gauche = self.canaux[0].clone();
                self.canaux.push(gauche);
                self
            }
            _ => {
                self.canaux.truncate(2);
                self
            }
        }
    }
}

pub fn lire(chemin: &Path) -> Result<Audio> {
    let fichier = File::open(chemin)
        .with_context(|| format!("ouverture de {}", chemin.display()))?;
    let flux = MediaSourceStream::new(Box::new(fichier), Default::default());

    let mut indice = Hint::new();
    if let Some(ext) = chemin.extension().and_then(|e| e.to_str()) {
        indice.with_extension(ext);
    }

    // enable_gapless retire le delai d'encodage du MP3 (1105 echantillons) :
    // sans lui les pistes sortent decalees de 25 ms par rapport a l'original.
    let options = FormatOptions { enable_gapless: true, ..Default::default() };
    let sonde = symphonia::default::get_probe()
        .format(&indice, flux, &options, &MetadataOptions::default())
        .context("format audio non reconnu")?;
    let mut lecteur = sonde.format;

    let piste = lecteur
        .tracks()
        .iter()
        .find(|p| p.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        .ok_or_else(|| anyhow!("aucune piste audio dans ce fichier"))?;
    let id_piste = piste.id;

    let mut decodeur = symphonia::default::get_codecs()
        .make(&piste.codec_params, &DecoderOptions::default())
        .context("codec non pris en charge")?;

    let mut taux = piste.codec_params.sample_rate.unwrap_or(44_100);
    let mut canaux: Vec<Vec<f32>> = Vec::new();
    let mut tampon: Option<SampleBuffer<f32>> = None;

    loop {
        let paquet = match lecteur.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break
            }
            Err(e) => return Err(e).context("lecture du flux audio"),
        };
        if paquet.track_id() != id_piste {
            continue;
        }

        match decodeur.decode(&paquet) {
            Ok(bloc) => {
                let spec = *bloc.spec();
                taux = spec.rate;
                let nb = spec.channels.count();
                if canaux.len() < nb {
                    canaux.resize(nb, Vec::new());
                }
                let tampon = tampon.get_or_insert_with(|| {
                    SampleBuffer::<f32>::new(bloc.capacity() as u64, spec)
                });
                tampon.copy_interleaved_ref(bloc);
                for (i, ech) in tampon.samples().iter().enumerate() {
                    canaux[i % nb].push(*ech);
                }
            }
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(e).context("decodage audio"),
        }
    }

    if canaux.iter().all(|c| c.is_empty()) {
        return Err(anyhow!("fichier audio vide"));
    }

    Ok(Audio { taux, canaux }.en_stereo())
}

pub fn ecrire_wav(chemin: &Path, audio: &Audio) -> Result<()> {
    if let Some(parent) = chemin.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let nb_canaux = audio.canaux.len().max(1) as u16;
    // 16 bits PCM : le format que tous les lecteurs savent ouvrir.
    let spec = hound::WavSpec {
        channels: nb_canaux,
        sample_rate: audio.taux,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut ecrivain = hound::WavWriter::create(chemin, spec)
        .with_context(|| format!("creation de {}", chemin.display()))?;
    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    for i in 0..longueur {
        for canal in &audio.canaux {
            let valeur = canal.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0);
            ecrivain.write_sample((valeur * i16::MAX as f32).round() as i16)?;
        }
    }
    ecrivain.finalize().context("fermeture du fichier WAV")?;
    Ok(())
}

/// Debit choisi pour les MP3 : a 256 kbps la perte est inaudible sur une sono,
/// et le fichier fait six fois moins que le WAV equivalent.
pub const DEBIT_MP3: mp3lame_encoder::Bitrate = mp3lame_encoder::Bitrate::Kbps256;

pub fn ecrire_mp3(chemin: &Path, audio: &Audio) -> Result<()> {
    use mp3lame_encoder::{Builder, DualPcm, FlushNoGap};

    if let Some(parent) = chemin.parent() {
        std::fs::create_dir_all(parent).ok();
    }

    let mut constructeur = Builder::new().ok_or_else(|| anyhow!("encodeur MP3 indisponible"))?;
    let erreur = |e: mp3lame_encoder::BuildError| anyhow!("reglage de l'encodeur MP3 : {e:?}");
    constructeur.set_num_channels(2).map_err(erreur)?;
    constructeur.set_sample_rate(audio.taux).map_err(erreur)?;
    constructeur.set_brate(DEBIT_MP3).map_err(erreur)?;
    constructeur.set_mode(mp3lame_encoder::Mode::JointStereo).map_err(erreur)?;
    // q=2 : la qualite d'encodage habituelle pour la musique, sans la lenteur de q=0.
    constructeur
        .set_quality(mp3lame_encoder::Quality::NearBest)
        .map_err(erreur)?;
    let mut encodeur = constructeur.build().map_err(erreur)?;

    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let canal = |i: usize, n: usize| -> f32 {
        audio
            .canaux
            .get(i)
            .and_then(|c| c.get(n))
            .copied()
            .unwrap_or(0.0)
            .clamp(-1.0, 1.0)
    };

    let mut flux: Vec<u8> = Vec::with_capacity(longueur / 4 + 8192);
    let bloc = 1 << 16;
    let mut gauche = Vec::with_capacity(bloc);
    let mut droite = Vec::with_capacity(bloc);
    let mut debut = 0;
    while debut < longueur {
        let fin = (debut + bloc).min(longueur);
        gauche.clear();
        droite.clear();
        for n in debut..fin {
            gauche.push(canal(0, n));
            droite.push(canal(1, n));
        }
        flux.reserve(mp3lame_encoder::max_required_buffer_size(gauche.len()));
        encodeur
            .encode_to_vec(DualPcm { left: &gauche, right: &droite }, &mut flux)
            .map_err(|e| anyhow!("encodage MP3 : {e:?}"))?;
        debut = fin;
    }
    // Une trame MP3 complete fait au plus 7200 octets.
    flux.reserve(7200);
    encodeur
        .flush_to_vec::<FlushNoGap>(&mut flux)
        .map_err(|e| anyhow!("fermeture du MP3 : {e:?}"))?;

    std::fs::write(chemin, &flux)
        .with_context(|| format!("ecriture de {}", chemin.display()))?;
    Ok(())
}

/// Changement de taux d'echantillonnage (interpolation de Catmull-Rom).
pub fn reechantillonner(audio: &Audio, taux_cible: u32) -> Audio {
    if audio.taux == taux_cible || audio.taux == 0 {
        return audio.clone();
    }
    let ratio = taux_cible as f64 / audio.taux as f64;
    let canaux = audio
        .canaux
        .iter()
        .map(|canal| {
            let longueur = (canal.len() as f64 * ratio).round() as usize;
            let lire = |i: isize| -> f32 {
                let i = i.clamp(0, canal.len() as isize - 1) as usize;
                canal.get(i).copied().unwrap_or(0.0)
            };
            (0..longueur)
                .map(|i| {
                    let position = i as f64 / ratio;
                    let base = position.floor() as isize;
                    let t = (position - base as f64) as f32;
                    let (p0, p1, p2, p3) =
                        (lire(base - 1), lire(base), lire(base + 1), lire(base + 2));
                    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
                    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
                    let c = -0.5 * p0 + 0.5 * p2;
                    (((a * t + b) * t + c) * t + p1).clamp(-1.0, 1.0)
                })
                .collect()
        })
        .collect();
    Audio { taux: taux_cible, canaux }
}
