// Ajouter une rythmique a un playback, calee sur ses vrais temps.
//
// Les instants viennent du suiveur de temps, pas d'une periode supposee : les
// coups tombent donc avec la musique meme si elle respire. Les sons sont ceux
// de la banque General MIDI, canal 10 (la batterie).
use crate::audio::Audio;
use crate::tempo::Grille;
use anyhow::{anyhow, Result};
use midly::num::{u15, u24, u28, u4, u7};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use std::path::Path;

/// Sons de batterie General MIDI, canal 10.
const GROSSE_CAISSE: u8 = 36;
const CAISSE_CLAIRE: u8 = 38;
const CHARLESTON: u8 = 42;
const CHARLESTON_OUVERT: u8 = 46;
const CYMBALE: u8 = 49;
const TAMBOURIN: u8 = 54;
const CONGA_AIGUE: u8 = 62;
const CONGA_GRAVE: u8 = 64;
const CLAVES: u8 = 75;

/// Un coup : a quelle position dans la mesure, sur quel son, a quelle force.
/// La position est en seiziemes : 0 = premier temps, 4 = deuxieme temps, etc.
struct Coup {
    pas: u8,
    son: u8,
    force: u8,
}

pub struct Motif {
    pub nom: &'static str,
    pub pour: &'static str,
    coups: &'static [Coup],
}

pub const MOTIFS: &[Motif] = &[
    Motif {
        nom: "Simple",
        pour: "grosse caisse et caisse claire, rien de plus : ca pose le chant sans l'encombrer",
        coups: &[
            Coup { pas: 0, son: GROSSE_CAISSE, force: 100 },
            Coup { pas: 4, son: CAISSE_CLAIRE, force: 92 },
            Coup { pas: 8, son: GROSSE_CAISSE, force: 95 },
            Coup { pas: 12, son: CAISSE_CLAIRE, force: 92 },
            Coup { pas: 0, son: CHARLESTON, force: 60 },
            Coup { pas: 4, son: CHARLESTON, force: 52 },
            Coup { pas: 8, son: CHARLESTON, force: 58 },
            Coup { pas: 12, son: CHARLESTON, force: 52 },
        ],
    },
    Motif {
        nom: "Entrainant",
        pour: "croches au charleston et contretemps a la grosse caisse : pour une entree ou une fete",
        coups: &[
            Coup { pas: 0, son: GROSSE_CAISSE, force: 104 },
            Coup { pas: 7, son: GROSSE_CAISSE, force: 78 },
            Coup { pas: 8, son: GROSSE_CAISSE, force: 96 },
            Coup { pas: 4, son: CAISSE_CLAIRE, force: 100 },
            Coup { pas: 12, son: CAISSE_CLAIRE, force: 100 },
            Coup { pas: 0, son: CHARLESTON, force: 70 },
            Coup { pas: 2, son: CHARLESTON, force: 48 },
            Coup { pas: 4, son: CHARLESTON, force: 64 },
            Coup { pas: 6, son: CHARLESTON, force: 48 },
            Coup { pas: 8, son: CHARLESTON, force: 70 },
            Coup { pas: 10, son: CHARLESTON, force: 48 },
            Coup { pas: 12, son: CHARLESTON, force: 64 },
            Coup { pas: 14, son: CHARLESTON_OUVERT, force: 58 },
        ],
    },
    Motif {
        nom: "Percussions",
        pour: "congas et claves, sans batterie : chaleureux, proche du chant africain",
        coups: &[
            Coup { pas: 0, son: CONGA_GRAVE, force: 96 },
            Coup { pas: 3, son: CONGA_AIGUE, force: 70 },
            Coup { pas: 4, son: CONGA_AIGUE, force: 82 },
            Coup { pas: 6, son: CONGA_GRAVE, force: 64 },
            Coup { pas: 8, son: CONGA_GRAVE, force: 92 },
            Coup { pas: 11, son: CONGA_AIGUE, force: 70 },
            Coup { pas: 12, son: CONGA_AIGUE, force: 86 },
            Coup { pas: 14, son: CONGA_GRAVE, force: 62 },
            Coup { pas: 0, son: CLAVES, force: 72 },
            Coup { pas: 6, son: CLAVES, force: 62 },
            Coup { pas: 10, son: CLAVES, force: 68 },
        ],
    },
    Motif {
        nom: "Doux",
        pour: "tambourin seul sur les temps : juste de quoi tenir l'assemblee ensemble",
        coups: &[
            Coup { pas: 0, son: TAMBOURIN, force: 76 },
            Coup { pas: 4, son: TAMBOURIN, force: 58 },
            Coup { pas: 8, son: TAMBOURIN, force: 70 },
            Coup { pas: 12, son: TAMBOURIN, force: 58 },
        ],
    },
];

pub fn par_nom(texte: &str) -> Option<&'static Motif> {
    let cherche: String = texte
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cherche.is_empty() {
        return None;
    }
    MOTIFS.iter().find(|m| {
        let nom: String = m
            .nom
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        nom.contains(&cherche)
    })
}

/// Place les coups du motif sur la grille, et rend leurs instants en secondes.
/// Chaque mesure est decoupee en seiziemes d'apres les temps REELS, donc un
/// passage qui respire garde sa rythmique en place.
pub fn instants(grille: &Grille, motif: &Motif) -> Vec<(f32, u8, u8)> {
    let mut sortie = Vec::new();
    let temps = &grille.temps;
    if temps.len() < 2 {
        return sortie;
    }
    // On part du premier debut de mesure connu.
    let depart = grille
        .mesures
        .first()
        .and_then(|m| temps.iter().position(|t| (t - m).abs() < 1e-4))
        .unwrap_or(0);

    let mut premier = depart;
    while premier + 4 < temps.len() {
        for coup in motif.coups {
            let temps_local = (coup.pas / 4) as usize;
            let fraction = (coup.pas % 4) as f32 / 4.0;
            let i = premier + temps_local;
            if i + 1 >= temps.len() {
                continue;
            }
            let instant = temps[i] + fraction * (temps[i + 1] - temps[i]);
            sortie.push((instant, coup.son, coup.force));
        }
        // Une cymbale tous les huit mesures, pour marquer les relances.
        let mesure = (premier - depart) / 4;
        if mesure % 8 == 0 && mesure > 0 {
            sortie.push((temps[premier], CYMBALE, 84));
        }
        premier += 4;
    }
    sortie.sort_by(|a, b| a.0.total_cmp(&b.0));
    sortie
}

/// Ecrit les coups dans un fichier MIDI. Un tic vaut une milliseconde, ce qui
/// evite toute carte de tempo : chaque coup est pose a son instant reel.
pub fn en_midi(coups: &[(f32, u8, u8)]) -> Result<Vec<u8>> {
    let mut piste: Vec<TrackEvent> = vec![TrackEvent {
        delta: u28::new(0),
        // 1 000 000 microsecondes par noire, et 1000 tics par noire : 1 tic = 1 ms.
        kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(1_000_000))),
    }];

    // Note on puis note off 60 ms plus tard, le tout trie par instant.
    let mut evenements: Vec<(u32, bool, u8, u8)> = Vec::new();
    for (instant, son, force) in coups {
        let debut = (instant * 1000.0).max(0.0) as u32;
        evenements.push((debut, true, *son, *force));
        evenements.push((debut + 60, false, *son, 0));
    }
    evenements.sort_by_key(|e| (e.0, e.1));

    let mut precedent = 0u32;
    for (instant, allumer, son, force) in evenements {
        let delta = instant.saturating_sub(precedent);
        precedent = instant;
        let message = if allumer {
            MidiMessage::NoteOn { key: u7::new(son.min(127)), vel: u7::new(force.min(127)) }
        } else {
            MidiMessage::NoteOff { key: u7::new(son.min(127)), vel: u7::new(0) }
        };
        piste.push(TrackEvent {
            delta: u28::new(delta),
            // Canal 10 (indice 9) : la batterie, en General MIDI.
            kind: TrackEventKind::Midi { channel: u4::new(9), message },
        });
    }
    piste.push(TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });

    let mut partition = Smf::new(Header::new(Format::SingleTrack, Timing::Metrical(u15::new(1000))));
    partition.tracks.push(piste);
    let mut octets = Vec::new();
    partition
        .write(&mut octets)
        .map_err(|e| anyhow!("ecriture du MIDI : {e}"))?;
    Ok(octets)
}

/// Melange la rythmique sous le playback. `niveau` 1,0 = aussi fort que le
/// playback ; 0,5 est un bon depart.
pub fn melanger(playback: &Audio, rythme: &Audio, niveau: f32) -> Audio {
    let nb = playback.canaux.len().max(1);
    let mut canaux: Vec<Vec<f32>> = (0..nb)
        .map(|c| {
            let p = playback.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            let r = rythme
                .canaux
                .get(c.min(rythme.canaux.len().saturating_sub(1)))
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            // On s'arrete a la longueur du playback : la rythmique ne doit pas
            // le prolonger.
            (0..p.len())
                .map(|i| p[i] + r.get(i).copied().unwrap_or(0.0) * niveau)
                .collect()
        })
        .collect();

    let crete = canaux
        .iter()
        .flat_map(|c| c.iter())
        .fold(0.0f32, |m, v| m.max(v.abs()));
    if crete > 0.99 {
        let reduction = 0.99 / crete;
        for canal in &mut canaux {
            for v in canal.iter_mut() {
                *v *= reduction;
            }
        }
    }
    Audio { taux: playback.taux, canaux }
}

/// Chaine complete : grille -> motif -> MIDI -> son -> melange.
pub fn ajouter(
    playback: &Audio,
    grille: &Grille,
    motif: &Motif,
    banque: &Path,
    niveau: f32,
    avancement: &dyn Fn(f32),
) -> Result<Audio> {
    let coups = instants(grille, motif);
    if coups.is_empty() {
        return Err(anyhow!("aucun temps exploitable dans cette chanson"));
    }
    let octets = en_midi(&coups)?;
    let fichier = std::env::temp_dir().join(format!("hira-rythme-{}.mid", std::process::id()));
    std::fs::write(&fichier, &octets)?;

    let instrument = crate::rejouer::Instrument {
        nom: "Batterie",
        programme: 0,
        pour: "",
    };
    let rythme = crate::rejouer::rendre(&fichier, banque, &instrument, playback.taux, avancement);
    std::fs::remove_file(&fichier).ok();
    Ok(melanger(playback, &rythme?, niveau))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grille_reguliere(bpm: f32, duree: f32) -> Grille {
        let periode = 60.0 / bpm;
        let temps: Vec<f32> = (0..)
            .map(|i| i as f32 * periode)
            .take_while(|t| *t < duree)
            .collect();
        let mesures = temps.iter().step_by(4).copied().collect();
        Grille { bpm, temps, mesures }
    }

    #[test]
    fn les_coups_tombent_sur_les_temps_et_entre_eux() {
        let grille = grille_reguliere(120.0, 8.0);
        let motif = par_nom("simple").unwrap();
        let coups = instants(&grille, motif);
        assert!(!coups.is_empty());
        // Tous les instants sont dans la chanson et dans l'ordre.
        for paire in coups.windows(2) {
            assert!(paire[0].0 <= paire[1].0, "coups mal ordonnes");
        }
        assert!(coups.last().unwrap().0 < 8.0);
        // La grosse caisse du premier temps tombe bien a zero.
        let premiere = coups.iter().find(|c| c.1 == GROSSE_CAISSE).unwrap();
        assert!(premiere.0.abs() < 1e-3, "premiere grosse caisse a {}", premiere.0);
    }

    /// Le point de tout l'exercice : si la chanson respire, les coups suivent.
    #[test]
    fn les_coups_suivent_une_grille_irreguliere() {
        // Des temps qui s'ecartent progressivement.
        let mut temps = vec![0.0f32];
        let mut periode = 0.50;
        while *temps.last().unwrap() < 10.0 {
            temps.push(temps.last().unwrap() + periode);
            periode *= 1.02;
        }
        let mesures = temps.iter().step_by(4).copied().collect();
        let grille = Grille { bpm: 120.0, temps: temps.clone(), mesures };
        let coups = instants(&grille, par_nom("simple").unwrap());

        // Chaque coup pose sur un temps entier doit coincider avec un temps reel.
        for (instant, son, _) in &coups {
            if *son != GROSSE_CAISSE && *son != CAISSE_CLAIRE {
                continue;
            }
            let ecart = temps
                .iter()
                .map(|t| (t - instant).abs())
                .fold(f32::MAX, f32::min);
            assert!(ecart < 1e-3, "coup a {instant:.3} s, loin de {ecart:.3} s d'un temps");
        }
    }

    #[test]
    fn le_midi_se_relit() {
        let grille = grille_reguliere(120.0, 6.0);
        let coups = instants(&grille, par_nom("entrainant").unwrap());
        let octets = en_midi(&coups).expect("ecriture");
        let relu = Smf::parse(&octets).expect("relecture");
        let notes = relu.tracks[0]
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    TrackEventKind::Midi { message: MidiMessage::NoteOn { .. }, .. }
                )
            })
            .count();
        assert_eq!(notes, coups.len(), "toutes les notes doivent etre ecrites");
        // Tout doit etre sur le canal de la batterie.
        for evenement in &relu.tracks[0] {
            if let TrackEventKind::Midi { channel, .. } = evenement.kind {
                assert_eq!(channel.as_int(), 9, "la batterie doit rester sur le canal 10");
            }
        }
    }

    #[test]
    fn on_retrouve_un_motif_par_son_nom() {
        assert!(par_nom("simple").is_some());
        assert!(par_nom("PERCUSSIONS").is_some());
        assert!(par_nom("doux").is_some());
        assert!(par_nom("valse").is_none());
    }
}
