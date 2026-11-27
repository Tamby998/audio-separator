// Seul endroit du projet qui parle a ONNX Runtime.
// Les erreurs d'ort ne traversent pas les fils d'execution : on les met en texte.
use anyhow::{anyhow, Result};
use ort::environment::Environment;
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use std::path::Path;
use std::sync::OnceLock;

/// L'environnement ONNX Runtime du processus, cree au premier besoin.
///
/// ONNX Runtime n'en accepte qu'un seul par processus : le creer une deuxieme
/// fois rend "only one environment is allowed per process" et le chargement du
/// deuxieme modele echoue. Tout code du projet qui ouvre une session ort doit
/// donc passer par ici plutot que d'appeler `ort::environment::init` lui-meme.
pub fn environnement() -> Result<&'static Environment> {
    static PARTAGE: OnceLock<std::result::Result<Environment, String>> = OnceLock::new();
    match PARTAGE.get_or_init(|| {
        ort::environment::init()
            .with_name("hira-masina")
            .build()
            .map_err(|e| e.to_string())
    }) {
        Ok(environnement) => Ok(environnement),
        Err(message) => Err(anyhow!("ONNX Runtime indisponible : {message}")),
    }
}

pub struct Modele {
    session: Session,
    nom_entree: String,
}

impl Modele {
    pub fn charger(chemin: &Path) -> Result<Self> {
        let environnement = environnement()?;

        let fils = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);

        // Chaque etape du constructeur rend un Result distinct : on les enchaine a la main.
        let constructeur = Session::builder(environnement)
            .map_err(|e| anyhow!("creation de la session : {e}"))?;
        let constructeur = constructeur
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow!("niveau d'optimisation : {e}"))?;
        let mut constructeur = constructeur
            .with_intra_threads(fils)
            .map_err(|e| anyhow!("nombre de fils : {e}"))?;
        let session = constructeur
            .commit_from_file(chemin)
            .map_err(|e| anyhow!("chargement du modele {} : {e}", chemin.display()))?;

        let nom_entree = session
            .inputs()
            .first()
            .map(|e| e.name().to_string())
            .unwrap_or_else(|| "input".to_string());

        Ok(Self { session, nom_entree })
    }

    /// Une passe du reseau : meme forme en entree et en sortie.
    pub fn executer(&mut self, forme: [i64; 4], donnees: Vec<f32>) -> Result<Vec<f32>> {
        let entree = Tensor::from_array((forme.to_vec(), donnees))
            .map_err(|e| anyhow!("tenseur d'entree : {e}"))?;
        let nom = self.nom_entree.clone();
        let sorties = self
            .session
            .run(ort::inputs![nom.as_str() => entree])
            .map_err(|e| anyhow!("inference ONNX : {e}"))?;
        let (_, valeurs) = sorties[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow!("lecture de la sortie du modele : {e}"))?;
        Ok(valeurs.to_vec())
    }
}
