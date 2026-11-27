// Rejouer la chanson sur un autre instrument.
//
// C'est la seule facon d'obtenir une VRAIE autre version : on ne retouche plus
// l'enregistrement, on relit les notes et on les fait jouer par un autre
// instrument. Les notes viennent d'une transcription (fichier MIDI), le son
// d'une banque General MIDI.
use crate::audio::Audio;
use anyhow::{anyhow, Context, Result};
use midly::{MidiMessage, Smf, TrackEvent, TrackEventKind};
use rustysynth::{MidiFile, MidiFileSequencer, SoundFont, Synthesizer, SynthesizerSettings};
use std::path::Path;
use std::sync::Arc;

/// Un instrument de la banque General MIDI.
pub struct Instrument {
    pub nom: &'static str,
    /// Numero du programme General MIDI.
    pub programme: i32,
    pub pour: &'static str,
}

pub const INSTRUMENTS: &[Instrument] = &[
    Instrument {
        nom: "Piano",
        programme: 0,
        pour: "l'accompagnement le plus sur pour une assemblee",
    },
    Instrument {
        nom: "Guitare seche",
        programme: 24,
        pour: "cordes nylon : intime, pour une veillee ou un petit groupe",
    },
    Instrument {
        nom: "Guitare folk",
        programme: 25,
        pour: "cordes acier : plus claire et plus presente que la nylon",
    },
    Instrument {
        nom: "Orgue d'eglise",
        programme: 19,
        pour: "pour un cantique traditionnel, et tres juste a Noel",
    },
    Instrument {
        nom: "Cordes",
        programme: 48,
        pour: "nappe douce pour l'adoration, sans rythme",
    },
    Instrument {
        nom: "Saxophone",
        programme: 65,
        pour: "pour porter la melodie sur un couplet instrumental",
    },
    Instrument {
        nom: "Trompette",
        programme: 56,
        pour: "eclatant : entree, sortie, fete",
    },
    Instrument {
        nom: "Flute",
        programme: 73,
        pour: "legere, elle fait entendre la melodie quand on apprend le chant",
    },
];

pub fn par_nom(texte: &str) -> Option<&'static Instrument> {
    let cherche: String = texte
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cherche.is_empty() {
        return None;
    }
    INSTRUMENTS.iter().find(|i| {
        let nom: String = i
            .nom
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        nom.contains(&cherche)
    })
}

/// Joue un fichier MIDI avec un instrument donne et rend l'audio.
pub fn rendre(
    midi: &Path,
    banque: &Path,
    instrument: &Instrument,
    taux: u32,
    avancement: &dyn Fn(f32),
) -> Result<Audio> {
    let mut fichier_banque = std::fs::File::open(banque)
        .with_context(|| format!("ouverture de la banque {}", banque.display()))?;
    let banque_sons = Arc::new(
        SoundFont::new(&mut fichier_banque)
            .map_err(|e| anyhow!("banque de sons illisible : {e}"))?,
    );

    let octets = std::fs::read(midi)
        .with_context(|| format!("ouverture de {}", midi.display()))?;
    // Le sequenceur remet les canaux a zero au demarrage et ne laisse pas y
    // toucher ensuite : on ecrit donc le changement d'instrument dans la
    // partition elle-meme.
    let octets = avec_instrument(&octets, instrument.programme as u8)?;
    let partition = Arc::new(
        MidiFile::new(&mut std::io::Cursor::new(octets))
            .map_err(|e| anyhow!("fichier MIDI illisible : {e}"))?,
    );

    let reglages = SynthesizerSettings::new(taux as i32);
    let synthetiseur = Synthesizer::new(&banque_sons, &reglages)
        .map_err(|e| anyhow!("synthetiseur : {e}"))?;
    let mut sequenceur = MidiFileSequencer::new(synthetiseur);
    sequenceur.play(&partition, false);

    // Une seconde de plus pour laisser les dernieres notes s'eteindre.
    let longueur = ((partition.get_length() + 1.0) * taux as f64) as usize;
    let mut gauche = vec![0.0f32; longueur];
    let mut droite = vec![0.0f32; longueur];

    let bloc = taux as usize;
    let mut position = 0;
    while position < longueur {
        let fin = (position + bloc).min(longueur);
        sequenceur.render(&mut gauche[position..fin], &mut droite[position..fin]);
        position = fin;
        avancement(position as f32 / longueur as f32);
    }

    // Mise a niveau : le synthetiseur sort souvent tres bas.
    let crete = gauche
        .iter()
        .chain(droite.iter())
        .fold(0.0f32, |m, v| m.max(v.abs()));
    if crete > 1e-5 && crete < 0.9 {
        let gain = 0.9 / crete;
        for v in gauche.iter_mut().chain(droite.iter_mut()) {
            *v *= gain;
        }
    }

    Ok(Audio { taux, canaux: vec![gauche, droite] })
}

/// Ajoute un changement d'instrument au debut de chaque piste, sur les canaux
/// qui portent des notes. Le canal 9 est laisse tranquille : c'est la batterie.
fn avec_instrument(octets: &[u8], programme: u8) -> Result<Vec<u8>> {
    let programme = programme.min(127);
    let mut partition = Smf::parse(octets).map_err(|e| anyhow!("MIDI illisible : {e}"))?;
    for piste in &mut partition.tracks {
        let mut canaux: Vec<u8> = Vec::new();
        let mut deja_regles: Vec<u8> = Vec::new();

        // On REMPLACE les changements d'instrument existants. Les transcriptions
        // en ecrivent un au tout debut (Basic Pitch met un piano electrique) :
        // se contenter d'inserer le notre le ferait ecraser aussitot.
        for evenement in piste.iter_mut() {
            if let TrackEventKind::Midi { channel, message } = &mut evenement.kind {
                let canal = channel.as_int();
                if canal == 9 {
                    continue;
                }
                if !canaux.contains(&canal) {
                    canaux.push(canal);
                }
                if let MidiMessage::ProgramChange { program } = message {
                    *program = programme.into();
                    if !deja_regles.contains(&canal) {
                        deja_regles.push(canal);
                    }
                }
            }
        }

        // Pour les canaux qui n'en avaient aucun, on en ajoute un au debut.
        for canal in canaux.into_iter().rev() {
            if deja_regles.contains(&canal) {
                continue;
            }
            piste.insert(
                0,
                TrackEvent {
                    delta: 0.into(),
                    kind: TrackEventKind::Midi {
                        channel: canal.into(),
                        message: MidiMessage::ProgramChange {
                            program: programme.into(),
                        },
                    },
                },
            );
        }
    }
    let mut sortie = Vec::new();
    partition
        .write(&mut sortie)
        .map_err(|e| anyhow!("ecriture du MIDI : {e}"))?;
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_retrouve_un_instrument_par_son_nom() {
        assert_eq!(par_nom("piano").map(|i| i.programme), Some(0));
        assert_eq!(par_nom("guitare seche").map(|i| i.programme), Some(24));
        assert_eq!(par_nom("ORGUE").map(|i| i.programme), Some(19));
        assert_eq!(par_nom("saxophone").map(|i| i.programme), Some(65));
        assert!(par_nom("cornemuse").is_none());
        assert!(par_nom("").is_none());
    }

    /// Le changement d'instrument doit apparaitre dans la partition reecrite,
    /// sinon tout ressortirait au piano quel que soit le choix.
    #[test]
    fn linstrument_est_bien_inscrit_dans_la_partition() {
        use midly::{Format, Header, Timing};
        // Une partition minimale : une note sur le canal 0.
        let mut piste = vec![
            TrackEvent {
                delta: 0.into(),
                kind: TrackEventKind::Midi {
                    channel: 0.into(),
                    message: MidiMessage::NoteOn { key: 60.into(), vel: 100.into() },
                },
            },
            TrackEvent {
                delta: 480.into(),
                kind: TrackEventKind::Midi {
                    channel: 0.into(),
                    message: MidiMessage::NoteOff { key: 60.into(), vel: 0.into() },
                },
            },
            TrackEvent { delta: 0.into(), kind: TrackEventKind::Meta(midly::MetaMessage::EndOfTrack) },
        ];
        let mut source = Smf::new(Header::new(Format::SingleTrack, Timing::Metrical(480.into())));
        source.tracks.push(std::mem::take(&mut piste));
        let mut octets = Vec::new();
        source.write(&mut octets).unwrap();

        let reecrit = avec_instrument(&octets, 65).expect("reecriture");
        let relu = Smf::parse(&reecrit).expect("relecture");
        let premier = relu.tracks[0][0].kind;
        match premier {
            TrackEventKind::Midi { channel, message: MidiMessage::ProgramChange { program } } => {
                assert_eq!(channel.as_int(), 0);
                assert_eq!(program.as_int(), 65, "le saxophone doit etre inscrit");
            }
            autre => panic!("premier evenement inattendu : {autre:?}"),
        }
    }

    /// Le cas qui m'a piege : la transcription ecrit deja son propre
    /// changement d'instrument. Si on se contente d'inserer le notre, le sien
    /// le remplace aussitot et tous les instruments sonnent pareil.
    #[test]
    fn un_instrument_deja_present_est_remplace_et_non_double() {
        use midly::{Format, Header, Timing};
        let piste = vec![
            TrackEvent {
                delta: 0.into(),
                kind: TrackEventKind::Midi {
                    channel: 0.into(),
                    // Piano electrique, comme Basic Pitch l'ecrit.
                    message: MidiMessage::ProgramChange { program: 4.into() },
                },
            },
            TrackEvent {
                delta: 5.into(),
                kind: TrackEventKind::Midi {
                    channel: 0.into(),
                    message: MidiMessage::NoteOn { key: 60.into(), vel: 96.into() },
                },
            },
            TrackEvent { delta: 0.into(), kind: TrackEventKind::Meta(midly::MetaMessage::EndOfTrack) },
        ];
        let mut source = Smf::new(Header::new(Format::SingleTrack, Timing::Metrical(480.into())));
        source.tracks.push(piste);
        let mut octets = Vec::new();
        source.write(&mut octets).unwrap();

        let relu = Smf::parse(&avec_instrument(&octets, 24).unwrap()).unwrap().make_static();
        let programmes: Vec<u8> = relu.tracks[0]
            .iter()
            .filter_map(|e| match e.kind {
                TrackEventKind::Midi { message: MidiMessage::ProgramChange { program }, .. } => {
                    Some(program.as_int())
                }
                _ => None,
            })
            .collect();
        assert_eq!(programmes, vec![24], "il doit rester un seul instrument, le notre");
    }

    #[test]
    fn les_programmes_sont_dans_la_norme_general_midi() {
        for instrument in INSTRUMENTS {
            assert!(
                (0..128).contains(&instrument.programme),
                "{} : programme {} hors norme",
                instrument.nom,
                instrument.programme
            );
        }
    }
}
