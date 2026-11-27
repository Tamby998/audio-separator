// Execution en arriere-plan : l'interface reste fluide pendant le calcul.
use crate::moteur::{self, Demande, Progression};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

pub struct Tache {
    pub recepteur: Receiver<Progression>,
    arret: Arc<AtomicBool>,
}

impl Tache {
    pub fn lancer(demande: Demande, reveil: impl Fn() + Send + Sync + 'static) -> Self {
        let (envoi, recepteur) = channel();
        let arret = Arc::new(AtomicBool::new(false));
        let drapeau = arret.clone();

        std::thread::Builder::new()
            .name("separation".into())
            .spawn(move || {
                // Mutex : le moteur veut un rappel partageable entre fils.
                let envoi = Mutex::new(envoi);
                let rapport: moteur::Rapport = Arc::new(move |p: Progression| {
                    if let Ok(voie) = envoi.lock() {
                        let _ = voie.send(p);
                    }
                    reveil();
                });
                let resultat = moteur::executer(&demande, rapport.clone(), drapeau.clone());
                let arret = drapeau.load(Ordering::Relaxed);
                rapport(issue(resultat, arret));
            })
            .expect("creation du fil de calcul");

        Self { recepteur, arret }
    }

    pub fn interrompre(&self) {
        self.arret.store(true, Ordering::Relaxed);
    }
}

/// Traduit la fin du calcul en progression a afficher.
///
/// Un arret demande fait remonter une erreur depuis l'etape en cours
/// (separation, paroles, instruments...) : chacune abandonne a sa facon. C'est
/// ici qu'on sait que l'arret a ete demande, donc que cet echec en decoule et
/// n'en est pas un. Une sortie reussie avec des fichiers reste un succes, meme
/// si l'arret est arrive juste apres.
fn issue(resultat: anyhow::Result<Vec<std::path::PathBuf>>, arret: bool) -> Progression {
    match resultat {
        Ok(fichiers) if !fichiers.is_empty() => Progression::Termine(fichiers),
        _ if arret => Progression::Arrete,
        Ok(fichiers) => Progression::Termine(fichiers),
        Err(e) => Progression::Erreur(format!("{e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn nom(progression: &Progression) -> &'static str {
        match progression {
            Progression::Termine(_) => "termine",
            Progression::Arrete => "arrete",
            Progression::Erreur(_) => "erreur",
            _ => "autre",
        }
    }

    #[test]
    fn un_arret_pendant_le_calcul_nest_pas_un_echec() {
        let interrompu = Err(anyhow::anyhow!("interrompu"));
        assert_eq!(nom(&issue(interrompu, true)), "arrete");
        // Meme chose quand l'etape rend une liste vide au lieu d'une erreur.
        assert_eq!(nom(&issue(Ok(Vec::new()), true)), "arrete");
    }

    #[test]
    fn un_vrai_echec_reste_un_echec() {
        let casse = Err(anyhow::anyhow!("format audio non reconnu"));
        let progression = issue(casse, false);
        assert_eq!(nom(&progression), "erreur");
        if let Progression::Erreur(message) = progression {
            assert!(message.contains("format audio"), "message : {message}");
        }
    }

    #[test]
    fn un_calcul_fini_juste_avant_larret_garde_ses_fichiers() {
        let fichiers = vec![PathBuf::from("playback.mp3")];
        assert_eq!(nom(&issue(Ok(fichiers.clone()), true)), "termine");
        assert_eq!(nom(&issue(Ok(fichiers), false)), "termine");
    }
}
