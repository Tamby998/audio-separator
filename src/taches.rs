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
                match moteur::executer(&demande, rapport.clone(), drapeau) {
                    Ok(fichiers) => rapport(Progression::Termine(fichiers)),
                    Err(e) => rapport(Progression::Erreur(format!("{e:#}"))),
                }
            })
            .expect("creation du fil de calcul");

        Self { recepteur, arret }
    }

    pub fn interrompre(&self) {
        self.arret.store(true, Ordering::Relaxed);
    }
}
