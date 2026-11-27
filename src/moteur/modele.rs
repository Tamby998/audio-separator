// Catalogue des modeles et telechargement au premier lancement.
use anyhow::{anyhow, Context, Result};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Un fichier de modele a recuperer une seule fois, puis garde sur le disque.
pub struct Telechargement {
    pub nom: &'static str,
    pub fichier: &'static str,
    pub octets: u64,
    pub sources: &'static [&'static str],
}

pub struct Fiche {
    pub source: Telechargement,
    /// Parametres MDX-Net propres a ce modele.
    pub n_fft: usize,
    pub hop: usize,
    pub dim_f: usize,
    pub dim_t: usize,
    pub compensation: f32,
    /// Piste que le reseau predit directement ; l'autre est obtenue par soustraction.
    pub piste_predite: &'static str,
    pub piste_restante: &'static str,
}

/// Modele par defaut : predit l'instrumental, la voix vient par soustraction.
pub const INSTRUMENTAL: Fiche = Fiche {
    source: Telechargement {
        nom: "UVR-MDX-NET Inst HQ 3",
        fichier: "UVR-MDX-NET-Inst_HQ_3.onnx",
        octets: 66_759_214,
        sources: &[
            "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Inst_HQ_3.onnx",
            "https://huggingface.co/seanghay/uvr_models/resolve/main/UVR-MDX-NET-Inst_HQ_3.onnx",
        ],
    },
    n_fft: 6144,
    hop: 1024,
    dim_f: 3072,
    dim_t: 256,
    compensation: 1.022,
    piste_predite: "playback",
    piste_restante: "voix",
};

/// Deuxieme modele de l'ensemble. Celui-ci predit la voix, l'autre le playback :
/// la moyenne de leurs deux estimations du playback enleve mieux la voix qu'un
/// seul modele. Parametres releves dans la table officielle d'UVR, a l'empreinte
/// MD5 de ses 10 240 000 derniers octets (77d07b2667ddf05b9e3175941b4454a0),
/// qui est la facon dont UVR identifie ses modeles.
pub const VOCALE: Fiche = Fiche {
    source: Telechargement {
        nom: "UVR-MDX-NET Voc FT",
        fichier: "UVR-MDX-NET-Voc_FT.onnx",
        octets: 66_762_490,
        sources: &[
            "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Voc_FT.onnx",
        ],
    },
    n_fft: 7680,
    hop: 1024,
    dim_f: 3072,
    dim_t: 256,
    compensation: 1.021,
    piste_predite: "voix",
    piste_restante: "playback",
};

/// Modele de transcription. La version quantifiee q5_0 pese 574 Mo au lieu de
/// 1,6 Go pour une qualite tres proche : c'est celle qui tient sur un portable.
pub const PAROLES: Telechargement = Telechargement {
    nom: "Whisper large-v3-turbo (q5_0)",
    fichier: "ggml-large-v3-turbo-q5_0.bin",
    octets: 574_041_195,
    sources: &[
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
    ],
};

pub fn dossier_modeles() -> PathBuf {
    if let Some(base) = dirs::data_dir() {
        base.join("hira-masina").join("modeles")
    } else {
        PathBuf::from("modeles")
    }
}

pub fn chemin(source: &Telechargement) -> PathBuf {
    dossier_modeles().join(source.fichier)
}

pub fn est_installe(source: &Telechargement) -> bool {
    let chemin = chemin(source);
    std::fs::metadata(&chemin)
        .map(|m| m.len() == source.octets)
        .unwrap_or(false)
}

/// Telecharge le modele si besoin. `avancement` recoit une fraction entre 0 et 1.
pub fn installer(source: &Telechargement, avancement: &dyn Fn(f32)) -> Result<PathBuf> {
    let destination = chemin(source);
    if est_installe(source) {
        return Ok(destination);
    }
    std::fs::create_dir_all(destination.parent().unwrap())
        .context("creation du dossier des modeles")?;

    let mut derniere_erreur = None;
    for adresse in source.sources {
        match telecharger(adresse, &destination, source.octets, avancement) {
            Ok(()) => return Ok(destination),
            Err(e) => derniere_erreur = Some(e),
        }
    }
    Err(derniere_erreur.unwrap_or_else(|| anyhow!("aucune source disponible")))
}

fn telecharger(source: &str, destination: &Path, octets: u64, avancement: &dyn Fn(f32)) -> Result<()> {
    let partiel = destination.with_extension("partiel");
    let reponse = ureq::get(source).call().context("connexion au serveur")?;
    let mut flux = reponse.into_body().into_reader();
    let mut fichier = std::fs::File::create(&partiel).context("creation du fichier")?;

    let mut tampon = vec![0u8; 1 << 16];
    let mut recus: u64 = 0;
    loop {
        let n = flux.read(&mut tampon).context("lecture du telechargement")?;
        if n == 0 {
            break;
        }
        fichier.write_all(&tampon[..n]).context("ecriture sur le disque")?;
        recus += n as u64;
        if octets > 0 {
            avancement((recus as f32 / octets as f32).min(1.0));
        }
    }
    fichier.flush()?;
    drop(fichier);

    if octets > 0 && recus != octets {
        std::fs::remove_file(&partiel).ok();
        return Err(anyhow!(
            "telechargement incomplet ({recus} octets sur {octets})"
        ));
    }
    std::fs::rename(&partiel, destination).context("installation du modele")?;
    Ok(())
}
