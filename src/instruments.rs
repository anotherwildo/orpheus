//! The instruments Orpheus can write parts for and tune: their strings,
//! ranges, clefs and transpositions.

use serde::{Deserialize, Serialize};

/// A note in a part, in concert pitch.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// seconds from the start of the song
    pub start: f64,
    pub end: f64,
    /// MIDI note number, concert pitch
    pub pitch: u8,
    pub velocity: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DrumPiece {
    Kick,
    Snare,
    HiHatClosed,
    HiHatOpen,
    TomHigh,
    TomMid,
    TomFloor,
    Crash,
    Ride,
}

impl DrumPiece {
    pub const ALL: [DrumPiece; 9] = [
        DrumPiece::Kick,
        DrumPiece::Snare,
        DrumPiece::HiHatClosed,
        DrumPiece::HiHatOpen,
        DrumPiece::TomHigh,
        DrumPiece::TomMid,
        DrumPiece::TomFloor,
        DrumPiece::Crash,
        DrumPiece::Ride,
    ];

    /// General MIDI drum note.
    pub fn gm(self) -> u8 {
        match self {
            DrumPiece::Kick => 36,
            DrumPiece::Snare => 38,
            DrumPiece::HiHatClosed => 42,
            DrumPiece::HiHatOpen => 46,
            DrumPiece::TomHigh => 50,
            DrumPiece::TomMid => 47,
            DrumPiece::TomFloor => 43,
            DrumPiece::Crash => 49,
            DrumPiece::Ride => 51,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DrumPiece::Kick => "Kick",
            DrumPiece::Snare => "Snare",
            DrumPiece::HiHatClosed => "Hi-hat",
            DrumPiece::HiHatOpen => "Open hi-hat",
            DrumPiece::TomHigh => "High tom",
            DrumPiece::TomMid => "Mid tom",
            DrumPiece::TomFloor => "Floor tom",
            DrumPiece::Crash => "Crash",
            DrumPiece::Ride => "Ride",
        }
    }

    /// Where it sits on the five-line percussion staff (MusicXML display step/octave)
    /// and whether it takes an x notehead.
    pub fn staff(self) -> (&'static str, u8, bool) {
        match self {
            DrumPiece::Kick => ("F", 4, false),
            DrumPiece::Snare => ("C", 5, false),
            DrumPiece::HiHatClosed => ("G", 5, true),
            DrumPiece::HiHatOpen => ("G", 5, true),
            DrumPiece::TomHigh => ("E", 5, false),
            DrumPiece::TomMid => ("D", 5, false),
            DrumPiece::TomFloor => ("A", 4, false),
            DrumPiece::Crash => ("A", 5, true),
            DrumPiece::Ride => ("F", 5, true),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrumHit {
    pub time: f64,
    pub piece: DrumPiece,
    pub velocity: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Clef {
    Treble,
    Bass,
    Grand,
    Percussion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Instrument {
    Guitar6,
    Guitar7,
    Bass4,
    Bass5,
    Drums,
    Keys,
    Vocals,
    Trumpet,
    Trombone,
    AltoSax,
    TenorSax,
    BariSax,
    Clarinet,
    Flute,
    FrenchHorn,
}

impl Instrument {
    pub const ALL: [Instrument; 15] = [
        Instrument::Guitar6,
        Instrument::Guitar7,
        Instrument::Bass4,
        Instrument::Bass5,
        Instrument::Drums,
        Instrument::Keys,
        Instrument::Vocals,
        Instrument::Trumpet,
        Instrument::Trombone,
        Instrument::AltoSax,
        Instrument::TenorSax,
        Instrument::BariSax,
        Instrument::Clarinet,
        Instrument::Flute,
        Instrument::FrenchHorn,
    ];

    pub const HORNS: [Instrument; 8] = [
        Instrument::Trumpet,
        Instrument::Trombone,
        Instrument::AltoSax,
        Instrument::TenorSax,
        Instrument::BariSax,
        Instrument::Clarinet,
        Instrument::Flute,
        Instrument::FrenchHorn,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Instrument::Guitar6 => "Guitar (6-string)",
            Instrument::Guitar7 => "Guitar (7-string)",
            Instrument::Bass4 => "Bass (4-string)",
            Instrument::Bass5 => "Bass (5-string)",
            Instrument::Drums => "Drums",
            Instrument::Keys => "Keys",
            Instrument::Vocals => "Vocals",
            Instrument::Trumpet => "Trumpet in B♭",
            Instrument::Trombone => "Trombone",
            Instrument::AltoSax => "Alto sax in E♭",
            Instrument::TenorSax => "Tenor sax in B♭",
            Instrument::BariSax => "Baritone sax in E♭",
            Instrument::Clarinet => "Clarinet in B♭",
            Instrument::Flute => "Flute",
            Instrument::FrenchHorn => "Horn in F",
        }
    }

    pub fn is_fretted(self) -> bool {
        matches!(
            self,
            Instrument::Guitar6 | Instrument::Guitar7 | Instrument::Bass4 | Instrument::Bass5
        )
    }

    pub fn is_horn(self) -> bool {
        Self::HORNS.contains(&self)
    }

    /// Standard tuning, low string first (MIDI note numbers).
    pub fn standard_tuning(self) -> Vec<u8> {
        match self {
            Instrument::Guitar6 => vec![40, 45, 50, 55, 59, 64],
            Instrument::Guitar7 => vec![35, 40, 45, 50, 55, 59, 64],
            Instrument::Bass4 => vec![28, 33, 38, 43],
            Instrument::Bass5 => vec![23, 28, 33, 38, 43],
            _ => vec![],
        }
    }

    /// Named alternate tunings, low string first.
    pub fn tunings(self) -> Vec<(&'static str, Vec<u8>)> {
        match self {
            Instrument::Guitar6 => vec![
                ("Standard (E A D G B E)", vec![40, 45, 50, 55, 59, 64]),
                ("Drop D", vec![38, 45, 50, 55, 59, 64]),
                ("E♭ standard", vec![39, 44, 49, 54, 58, 63]),
                ("D standard", vec![38, 43, 48, 53, 57, 62]),
                ("Drop C", vec![36, 43, 48, 53, 57, 62]),
                ("Open G", vec![38, 43, 50, 55, 59, 62]),
                ("Open D", vec![38, 45, 50, 54, 57, 62]),
                ("DADGAD", vec![38, 45, 50, 55, 57, 62]),
            ],
            Instrument::Guitar7 => vec![
                ("Standard (B E A D G B E)", vec![35, 40, 45, 50, 55, 59, 64]),
                ("Drop A", vec![33, 40, 45, 50, 55, 59, 64]),
            ],
            Instrument::Bass4 => vec![
                ("Standard (E A D G)", vec![28, 33, 38, 43]),
                ("Drop D", vec![26, 33, 38, 43]),
                ("E♭ standard", vec![27, 32, 37, 42]),
                ("D standard", vec![26, 31, 36, 41]),
            ],
            Instrument::Bass5 => vec![
                ("Standard (B E A D G)", vec![23, 28, 33, 38, 43]),
                ("High C (E A D G C)", vec![28, 33, 38, 43, 48]),
            ],
            _ => vec![],
        }
    }

    pub fn frets(self) -> u8 {
        match self {
            Instrument::Bass4 | Instrument::Bass5 => 21,
            _ => 24,
        }
    }

    /// How many semitones above concert pitch the part is written.
    pub fn transposition(self) -> i8 {
        match self {
            // guitar and bass are written an octave above where they sound
            Instrument::Guitar6 | Instrument::Guitar7 | Instrument::Bass4 | Instrument::Bass5 => 12,
            Instrument::Trumpet | Instrument::Clarinet => 2,
            Instrument::TenorSax => 14,
            Instrument::AltoSax => 9,
            Instrument::BariSax => 21,
            Instrument::FrenchHorn => 7,
            _ => 0,
        }
    }

    /// Sounding range (concert MIDI notes); transcribed notes outside it are
    /// moved by octaves.
    pub fn range(self) -> (u8, u8) {
        match self {
            Instrument::Guitar6 => (40, 88),
            Instrument::Guitar7 => (35, 88),
            Instrument::Bass4 => (28, 67),
            Instrument::Bass5 => (23, 67),
            Instrument::Keys => (21, 108),
            Instrument::Vocals => (40, 84),
            Instrument::Trumpet => (52, 82),
            Instrument::Trombone => (40, 72),
            Instrument::AltoSax => (49, 81),
            Instrument::TenorSax => (44, 76),
            Instrument::BariSax => (36, 69),
            Instrument::Clarinet => (50, 91),
            Instrument::Flute => (60, 96),
            Instrument::FrenchHorn => (34, 77),
            Instrument::Drums => (0, 127),
        }
    }

    pub fn clef(self) -> Clef {
        match self {
            Instrument::Drums => Clef::Percussion,
            Instrument::Keys => Clef::Grand,
            Instrument::Trombone => Clef::Bass,
            _ => Clef::Treble,
        }
    }

    /// GM program for MIDI export and the backing track.
    pub fn gm_program(self) -> u8 {
        match self {
            Instrument::Guitar6 | Instrument::Guitar7 => 29,
            Instrument::Bass4 | Instrument::Bass5 => 33,
            Instrument::Keys => 0,
            Instrument::Vocals => 52,
            Instrument::Trumpet => 56,
            Instrument::Trombone => 57,
            Instrument::AltoSax => 65,
            Instrument::TenorSax => 66,
            Instrument::BariSax => 67,
            Instrument::Clarinet => 71,
            Instrument::Flute => 73,
            Instrument::FrenchHorn => 60,
            Instrument::Drums => 0,
        }
    }

    /// Notes for the tuner's "strings" row. Horns tune to their usual
    /// concert tuning note.
    pub fn tuner_notes(self) -> Vec<u8> {
        if self.is_fretted() {
            return self.standard_tuning();
        }
        match self {
            Instrument::Trumpet
            | Instrument::Clarinet
            | Instrument::TenorSax
            | Instrument::Trombone => vec![58], // concert B♭
            Instrument::AltoSax | Instrument::BariSax => vec![61, 58],
            Instrument::Flute => vec![70, 69],
            Instrument::FrenchHorn => vec![65, 58],
            _ => vec![],
        }
    }

    /// Put a concert pitch into this instrument's range by octaves.
    pub fn fold(self, p: u8) -> u8 {
        let (lo, hi) = self.range();
        let mut p = p as i32;
        while p < lo as i32 {
            p += 12;
        }
        while p > hi as i32 {
            p -= 12;
        }
        p.clamp(0, 127) as u8
    }
}

pub const NOTE_NAMES: [&str; 12] = [
    "C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B",
];

pub fn note_name(p: u8) -> String {
    format!("{}{}", NOTE_NAMES[(p % 12) as usize], (p as i32 / 12) - 1)
}

pub fn midi_to_hz(p: f32, a4: f32) -> f32 {
    a4 * 2f32.powf((p - 69.0) / 12.0)
}

pub fn hz_to_midi(f: f32, a4: f32) -> f32 {
    69.0 + 12.0 * (f / a4).log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_folding() {
        assert_eq!(note_name(69), "A4");
        assert_eq!(note_name(40), "E2");
        assert_eq!(Instrument::Bass4.fold(80), 56);
        assert_eq!(Instrument::Flute.fold(40), 64);
        assert!((hz_to_midi(440.0, 440.0) - 69.0).abs() < 1e-5);
    }
}
