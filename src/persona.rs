//! The figures the Full pop-up can show, one row each: the name the config file takes, the label
//! the settings picker shows and the baked art (`ui/popup/`, made by the site's bake). The
//! config, the pop-up and the picker all read this table; a new figure is its frames and one row.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The baked head poses: `YAWS` angles from looking left to looking right (the middle one faces
/// front) by `PITCHES` angles from looking up to looking down (the middle one is level).
pub const YAWS: usize = 9;
pub const PITCHES: usize = 3;

/// One head pose as PNG bytes: the dark silhouette, then the lit figure. Neither has a mouth; the
/// app draws one of the figure's mouth sprites where the pose's anchor says.
pub type Pose = [&'static [u8]; 2];

/// One figure's art: its poses by yaw then pitch, its three mouth sprites (closed, half, open),
/// the shocked frame (whole, mouth and all), and the anchors, a JSON table (`<name>-pose.json`) of
/// where each pose's mouth goes.
pub struct Art {
    pub poses: [[Pose; PITCHES]; YAWS],
    pub mouths: [&'static [u8]; 3],
    pub shocked: &'static [u8],
    pub anchors: &'static str,
}

struct Row {
    name: &'static str,
    label: &'static str,
    art: Art,
}

macro_rules! row {
    ($who:literal, $label:literal) => {
        Row {
            name: $who,
            label: $label,
            art: Art {
                poses: [
                    yaw!($who, "0"),
                    yaw!($who, "1"),
                    yaw!($who, "2"),
                    yaw!($who, "3"),
                    yaw!($who, "4"),
                    yaw!($who, "5"),
                    yaw!($who, "6"),
                    yaw!($who, "7"),
                    yaw!($who, "8"),
                ],
                mouths: [
                    include_bytes!(concat!("ui/popup/", $who, "-mouth-closed.png")),
                    include_bytes!(concat!("ui/popup/", $who, "-mouth-half.png")),
                    include_bytes!(concat!("ui/popup/", $who, "-mouth-open.png")),
                ],
                shocked: include_bytes!(concat!("ui/popup/", $who, "-shocked.png")),
                anchors: include_str!(concat!("ui/popup/", $who, "-pose.json")),
            },
        }
    };
}

/// One yaw of one figure: its three pitches.
macro_rules! yaw {
    ($who:literal, $y:literal) => {
        [
            pose!($who, $y, "0"),
            pose!($who, $y, "1"),
            pose!($who, $y, "2"),
        ]
    };
}

macro_rules! pose {
    ($who:literal, $y:literal, $p:literal) => {
        [
            include_bytes!(concat!(
                "ui/popup/",
                $who,
                "-silhouette-",
                $y,
                "-",
                $p,
                ".png"
            )) as &[u8],
            include_bytes!(concat!("ui/popup/", $who, "-lit-", $y, "-", $p, ".png")) as &[u8],
        ]
    };
}

const ROWS: [Row; 2] = [row!("glen", "Glen"), row!("linda", "Linda")];

/// A figure: a row of the table, by place.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Persona(usize);

impl Persona {
    pub const COUNT: usize = ROWS.len();

    pub fn all() -> impl Iterator<Item = Persona> {
        (0..ROWS.len()).map(Persona)
    }

    pub fn named(name: &str) -> Option<Persona> {
        Persona::all().find(|p| p.name() == name)
    }

    /// The place in the table, below `COUNT`.
    pub fn index(self) -> usize {
        self.0
    }

    pub fn name(self) -> &'static str {
        ROWS[self.0].name
    }

    pub fn label(self) -> &'static str {
        ROWS[self.0].label
    }

    pub fn art(self) -> &'static Art {
        &ROWS[self.0].art
    }
}

impl Serialize for Persona {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Persona {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Persona::named(&name).ok_or_else(|| {
            let known: Vec<_> = Persona::all().map(Persona::name).collect();
            D::Error::custom(format!(
                "unknown persona {name:?}; known: {}",
                known.join(", ")
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figure_is_its_name_in_the_config_and_an_unknown_name_lists_the_known_ones() {
        for p in Persona::all() {
            let text = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<Persona>(&text).unwrap(), p);
        }
        let err = serde_json::from_str::<Persona>("\"zed\"").unwrap_err();
        let said = err.to_string();
        assert!(
            said.contains("zed") && said.contains("glen, linda"),
            "{said}"
        );
    }

    #[test]
    fn names_are_unique_and_every_figure_has_all_its_frames() {
        let names: Vec<_> = Persona::all().map(Persona::name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
        assert!(
            Persona::all().all(|p| {
                let art = p.art();
                art.poses.iter().flatten().flatten().all(|f| !f.is_empty())
                    && art.mouths.iter().all(|m| !m.is_empty())
                    && !art.shocked.is_empty()
            }),
            "a frame is empty"
        );
    }
}
