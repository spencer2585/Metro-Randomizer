//! Emerald's opening, played by the app. AP's ROM keeps the vanilla start:
//! Birch's speech (boy/girl, name), the moving truck, setting the clock in your
//! room, Mom and the TV, the rival's house, then Route 101 where Birch is chased
//! and you pick your starter from his bag, a battle, and Birch's lab.
//!
//! The script decides from the game's state each frame (map, position, story
//! flags), so it doesn't depend on exact timing:
//!   * outside the overworld (speech, naming, clock, bag, battle): menus are found
//!     on screen (the boy/girl menu, the starter bag, YES/NO boxes) and answered;
//!     everything else is mashed with A;
//!   * in the overworld: walk to the next spot for the current story step and
//!     interact there; text is cleared with B (B never starts a conversation);
//!     YES/NO boxes get YES (naming screens are left empty: the run's name is
//!     written afterwards, and an empty nickname is the species name).
//!
//! It ends in Birch's lab with the starter: the player takes over there, or (door
//! runs) the script walks out of the lab door, which is the game's first door.
//! If nothing changes for a while, the console is reset and it tries again.

use crate::gen3::Gen3;
use crate::{Memory, PrepInput};
use retro_host::joypad;

// Story flags (pokeemerald constants, AP's flag numbering).
const FLAG_SET_WALL_CLOCK: usize = 81;
const FLAG_MET_RIVAL_MOM: usize = 87;
const FLAG_SYS_POKEMON_GET: usize = 2144;
/// The poké ball in the rival's room is gone (you met the rival): May's / Brendan's.
const FLAG_MAYS_BALL: usize = 818;
const FLAG_BRENDANS_BALL: usize = 817;

/// (map group, map number)
type Map = (u8, u8);
const TRUCK: Map = (25, 40);
const LITTLEROOT: Map = (0, 9);
const ROUTE_101: Map = (0, 16);
const LAB: Map = (1, 4);
const BRENDAN_1F: Map = (1, 0);
const BRENDAN_2F: Map = (1, 1);
const MAY_1F: Map = (1, 2);
const MAY_2F: Map = (1, 3);

/// One house's layout (Brendan's and May's are mirror images).
struct House {
    f1: Map,
    f2: Map,
    /// Littleroot tile in front of the door (outside), and the door's x.
    door_x: i16,
    /// 1F: the door mat (walk down from it to leave) and the stairs (walk up from below).
    mat: (i16, i16),
    stairs_1f: (i16, i16),
    /// 2F: where you arrive from the stairs (walk up from below it to go down).
    stairs_2f: (i16, i16),
    /// 2F: stand here facing up for the clock.
    clock: (i16, i16),
    /// 2F: stand here, face `ball_dir`, for the rival's poké ball.
    ball: (i16, i16),
    ball_dir: u16,
    ball_flag: usize,
}

const BRENDANS: House = House {
    f1: BRENDAN_1F,
    f2: BRENDAN_2F,
    door_x: 5,
    mat: (8, 8),
    stairs_1f: (8, 2),
    stairs_2f: (7, 1),
    clock: (5, 2),
    ball: (4, 4),
    ball_dir: joypad::LEFT,
    ball_flag: FLAG_BRENDANS_BALL,
};
const MAYS: House = House {
    f1: MAY_1F,
    f2: MAY_2F,
    door_x: 14,
    mat: (2, 8),
    stairs_1f: (2, 2),
    stairs_2f: (1, 1),
    clock: (3, 2),
    ball: (4, 4),
    ball_dir: joypad::RIGHT,
    ball_flag: FLAG_MAYS_BALL,
};

/// The bag on Route 101: stand here, face up.
const BAG: (i16, i16) = (7, 15);
/// Leaving Littleroot to the north.
const NORTH_EXIT_X: i16 = 11;
/// The lab's door mat (walk down from it to leave).
const LAB_MAT: (i16, i16) = (6, 12);

pub struct Opening {
    girl: bool,
    starter: usize,
    /// Frames spent on the current screen menu (boy/girl, bag, YES/NO).
    menu_t: u32,
    /// Interaction timer while standing at a spot.
    act_t: u32,
    /// Frames in the lab with the starter (text is cleared before taking over).
    lab_t: u32,
    /// Last state seen, and when it last changed (to spot being stuck).
    last: Vec<u8>,
    changed_at: u32,
    done_at: Option<u32>,
    /// The last overworld map.
    map: Map,
}

/// What to do in the overworld right now.
enum Goal {
    /// Walk to the tile, then keep pressing `dir` (through a door or stairs).
    Through((i16, i16), u16),
    /// Walk to the tile, face `dir`, press A.
    Interact((i16, i16), u16),
    /// Hold a direction (the truck).
    Hold(u16),
    /// Just clear text.
    Text,
}

impl Opening {
    pub fn new(girl: bool, starter: usize) -> Opening {
        Opening { girl, starter, menu_t: 0, act_t: 0, lab_t: 0, last: Vec::new(), changed_at: 0, done_at: None, map: (0, 0) }
    }

    /// The opening is played: what's left is walking out of the lab.
    pub fn done(&self) -> bool {
        self.done_at.is_some()
    }

    fn houses(&self) -> (&'static House, &'static House) {
        if self.girl { (&MAYS, &BRENDANS) } else { (&BRENDANS, &MAYS) }
    }

    pub fn input(&mut self, g: &Gen3, mem: &mut dyn Memory, frame: u32, attempt: u32, to_door: bool) -> PrepInput {
        if frame == 0 {
            *self = Opening::new(self.girl, self.starter);
        }
        // Stuck (nothing changed for 20 s): start over.
        let state = self.snapshot(g, mem);
        if state != self.last {
            self.last = state;
            self.changed_at = frame;
        } else if frame - self.changed_at > 1200 && self.done_at.is_none() {
            return PrepInput::Restart;
        }

        if let Some(t) = self.done_at {
            if !to_door {
                return if frame - t > 20 { PrepInput::InControl } else { PrepInput::Press(0) };
            }
            return PrepInput::Press(self.walk(g, mem, frame, Goal::Through(LAB_MAT, joypad::DOWN)));
        }

        if !g.in_overworld(mem) {
            self.act_t = 0;
            // Opening Birch's bag: no mashing until his starters are on screen (an
            // early A would take the one in the middle).
            let picking = self.map == ROUTE_101 && mem.read(g.party() + 8, 1).is_some_and(|b| b[0] == 0);
            return PrepInput::Press(self.screens(mem, frame, attempt, picking));
        }
        // A YES/NO box in the overworld ("give a nickname?", Birch's "go meet my
        // kid?", which he asks until you say yes): YES.
        if let Some(b) = self.yes_no(mem, 161, 213) {
            return PrepInput::Press(b);
        }
        self.menu_t = 0;
        let Some(sb1) = g.save_block(mem) else { return PrepInput::Press(0) };
        let flag = |f: usize| mem.read(sb1 + g.flags_offset() + f / 8, 1).is_some_and(|b| b[0] & (1 << (f % 8)) != 0);
        let Some(here) = mem.read(sb1 + 4, 2) else { return PrepInput::Press(0) };
        let map: Map = (here[0], here[1]);
        self.map = map;
        let (home, rival) = self.houses();

        let goal = if map == TRUCK {
            Goal::Hold(joypad::RIGHT)
        } else if map == LAB {
            if !flag(FLAG_SYS_POKEMON_GET) {
                Goal::Text
            } else {
                self.lab_t += 1;
                if self.lab_t > 600 {
                    if !g.choices_took(mem) && attempt < 4 {
                        return PrepInput::Restart;
                    }
                    g.write_names(mem);
                    self.done_at = Some(frame);
                    return PrepInput::Press(0);
                }
                Goal::Text
            }
        } else if !flag(FLAG_SET_WALL_CLOCK) {
            if map == home.f1 {
                Goal::Through(home.stairs_1f, joypad::UP)
            } else if map == home.f2 {
                Goal::Interact(home.clock, joypad::UP)
            } else {
                Goal::Text
            }
        } else if !flag(FLAG_MET_RIVAL_MOM) {
            if map == home.f2 {
                Goal::Through((home.stairs_2f.0, home.stairs_2f.1 + 1), joypad::UP)
            } else if map == home.f1 {
                Goal::Through(home.mat, joypad::DOWN)
            } else if map == LITTLEROOT {
                self.littleroot(mem, sb1, rival.door_x)
            } else {
                Goal::Text
            }
        } else if !flag(rival.ball_flag) {
            if map == rival.f1 {
                Goal::Through(rival.stairs_1f, joypad::UP)
            } else if map == rival.f2 {
                Goal::Interact(rival.ball, rival.ball_dir)
            } else if map == LITTLEROOT {
                self.littleroot(mem, sb1, rival.door_x)
            } else {
                Goal::Text
            }
        } else if !flag(FLAG_SYS_POKEMON_GET) {
            if map == rival.f2 {
                Goal::Through((rival.stairs_2f.0, rival.stairs_2f.1 + 1), joypad::UP)
            } else if map == rival.f1 {
                Goal::Through(rival.mat, joypad::DOWN)
            } else if map == LITTLEROOT {
                self.littleroot(mem, sb1, NORTH_EXIT_X)
            } else if map == ROUTE_101 {
                Goal::Interact(BAG, joypad::UP)
            } else {
                Goal::Text
            }
        } else {
            Goal::Text
        };
        PrepInput::Press(self.walk(g, mem, frame, goal))
    }

    /// Littleroot: along the row below the houses to `x`, then up (into a house
    /// or out of town to the north).
    fn littleroot(&self, mem: &dyn Memory, sb1: usize, x: i16) -> Goal {
        let y = pos(mem, sb1).map(|p| p.1).unwrap_or(9);
        if x == NORTH_EXIT_X {
            // Up the street once on the right column.
            let at_x = pos(mem, sb1).is_some_and(|p| p.0 == x);
            return Goal::Through((x, if at_x { y.min(9) } else { 9 }), joypad::UP);
        }
        Goal::Through((x, 9), joypad::UP)
    }

    fn walk(&mut self, g: &Gen3, mem: &dyn Memory, frame: u32, goal: Goal) -> u16 {
        let b = if frame % 8 == 0 { joypad::B } else { 0 };
        let Some(sb1) = g.save_block(mem) else { return 0 };
        let Some((x, y)) = pos(mem, sb1) else { return 0 };
        let toward = |t: (i16, i16)| -> Option<u16> {
            if x < t.0 {
                Some(joypad::RIGHT)
            } else if x > t.0 {
                Some(joypad::LEFT)
            } else if y < t.1 {
                Some(joypad::DOWN)
            } else if y > t.1 {
                Some(joypad::UP)
            } else {
                None
            }
        };
        match goal {
            Goal::Text => {
                self.act_t = 0;
                b
            }
            Goal::Hold(d) => d | b,
            Goal::Through(t, d) => {
                self.act_t = 0;
                toward(t).unwrap_or(d) | b
            }
            Goal::Interact(t, d) => match toward(t) {
                Some(step) => {
                    self.act_t = 0;
                    step | b
                }
                None => {
                    // Face it, wait, A; then let the text run (cleared with B), and retry.
                    self.act_t += 1;
                    let t = self.act_t % 150;
                    if t < 2 {
                        d
                    } else if (14..16).contains(&t) {
                        joypad::A
                    } else if t > 60 {
                        b
                    } else {
                        0
                    }
                }
            },
        }
    }

    /// Screens outside the overworld: answer the menus we know, mash A otherwise.
    fn screens(&mut self, mem: &dyn Memory, frame: u32, attempt: u32, picking: bool) -> u16 {
        let px = |x: u32, y: u32| mem.pixel(x, y);
        let white = |x: u32, y: u32| px(x, y).is_some_and(|p| p.iter().all(|&c| c > 240));
        // Boy/girl menu (top left, during Birch's speech): (down, release) x choice, then A.
        let frame_col = Some([115, 105, 132]);
        if px(20, 48) == frame_col && px(40, 36) == frame_col && px(60, 36) == frame_col {
            return self.menu(6, self.girl as u32, joypad::DOWN);
        }
        // Birch's bag: Torchic (middle) is picked first; left/right for the others.
        let bag = Some([57, 89, 49]);
        if px(2, 2) == bag && px(238, 80) == bag && px(2, 150) == bag && !white(215, 72) {
            let (n, dir) = match self.starter {
                0 => (1, joypad::LEFT),
                2 => (1, joypad::RIGHT),
                _ => (0, 0),
            };
            return self.menu(45, n, dir);
        }
        // YES/NO box at the right (the clock, the bag): YES.
        if let Some(b) = self.yes_no(mem, 185, 238) {
            return b;
        }
        // Naming (you, then "give a nickname?" says YES): leave it empty, OK. You get
        // the run's name afterwards; an empty nickname is the species name.
        let bar = Some([16, 113, 231]);
        if px(2, 2) == bar && px(100, 3) == bar && px(230, 3) == bar {
            self.menu_t += 1;
            let t = self.menu_t % 60;
            return if t == 10 || t == 11 {
                joypad::START
            } else if t == 30 || t == 31 {
                joypad::A
            } else {
                0
            };
        }
        self.menu_t = 0;
        if picking {
            return 0;
        }
        crate::mash(frame + attempt * 7)
    }

    /// A YES/NO box with its frame at x = `left` and `right`: put the cursor on
    /// YES, then A. None if there's no such box.
    fn yes_no(&mut self, mem: &dyn Memory, left: u32, right: u32) -> Option<u16> {
        let dark = |x: u32, y: u32| mem.pixel(x, y).is_some_and(|p| (p[0] as u32 + p[1] as u32 + p[2] as u32) < 400);
        let white = |x: u32, y: u32| mem.pixel(x, y).is_some_and(|p| p.iter().all(|&c| c > 240));
        let mid = (left + right) / 2;
        if !(dark(left, 88) && dark(right, 88) && white(mid, 72) && white(mid, 102)) {
            return None;
        }
        let cx = left + 8;
        let on = |y0: u32| (cx..cx + 7).any(|x| (y0..y0 + 8).any(|y| dark(x, y)));
        self.menu_t += 1;
        let t = self.menu_t % 24;
        Some(if on(92) && !on(76) {
            if t < 2 { joypad::UP } else { 0 }
        } else if t == 12 || t == 13 {
            joypad::A
        } else {
            0
        })
    }

    /// In a menu: wait `wait` frames, (dir, release) x n, then A; repeat if it's still up.
    fn menu(&mut self, wait: u32, n: u32, dir: u16) -> u16 {
        self.menu_t += 1;
        let t = self.menu_t;
        let end = wait + 4 + 8 * n;
        if t >= wait && t < wait + 8 * n && (t - wait) % 8 < 2 {
            dir
        } else if t == end || t == end + 1 {
            joypad::A
        } else {
            if t > end + 60 {
                self.menu_t = 0;
            }
            0
        }
    }

    fn snapshot(&self, g: &Gen3, mem: &dyn Memory) -> Vec<u8> {
        let mut v = vec![g.in_overworld(mem) as u8];
        if let Some(sb1) = g.save_block_any(mem) {
            v.extend(mem.read(sb1, 6).unwrap_or_default());
            v.extend(mem.read(sb1 + g.flags_offset(), 0x12C).unwrap_or_default());
        }
        if !g.in_overworld(mem) {
            // Menus and battles: any change on screen counts.
            for (x, y) in [(120, 40), (60, 100), (200, 120), (30, 140)] {
                v.extend(mem.pixel(x, y).unwrap_or_default());
            }
        }
        v
    }
}

fn pos(mem: &dyn Memory, sb1: usize) -> Option<(i16, i16)> {
    let p = mem.read(sb1, 4)?;
    Some((i16::from_le_bytes([p[0], p[1]]), i16::from_le_bytes([p[2], p[3]])))
}
