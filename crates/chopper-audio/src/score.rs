//! The score follows the war. A new war starts after 30 seconds, so keep
//! the ending latched on the mixer until the final recording has finished.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Mood {
    Flight,
    LastStand,
    Won,
    Lost,
}

impl Mood {
    pub fn for_war(over: Option<bool>, (ours, held): (usize, usize)) -> Self {
        match over {
            Some(true) => Self::Won,
            Some(false) => Self::Lost,
            None if ours * 4 < held => Self::LastStand,
            None => Self::Flight,
        }
    }
}

const LAST_STAND: u32 = 7;
const VICTORY: u32 = 8;
const FEDERATION: u32 = 9;
const HORROR: u32 = 10;

pub struct Score {
    seed: u32,
    order: [u32; 6],
    cursor: usize,
    mood: Mood,
    ending: Option<u32>,
    current: Option<u32>,
}

impl Score {
    pub fn new(seed: u32) -> Self {
        Self {
            seed: seed | 1,
            order: [1, 2, 3, 4, 5, 6],
            cursor: 6,
            mood: Mood::Flight,
            ending: None,
            current: None,
        }
    }

    // Music has its own random stream. It never advances the simulation RNG.
    fn random(&mut self, n: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as usize % n
    }

    fn wanted(&self) -> u32 {
        self.ending.unwrap_or(if self.mood == Mood::LastStand { LAST_STAND } else { 0 })
    }

    fn choose(&mut self) -> u32 {
        let mut theme = self.wanted();
        if theme == 0 {
            if self.cursor == self.order.len() {
                for i in (1..self.order.len()).rev() {
                    let j = self.random(i + 1);
                    self.order.swap(i, j);
                }
                self.cursor = 0;
            }
            theme = self.order[self.cursor];
            self.cursor += 1;
        }
        (theme - 1) * 2 + self.random(2) as u32
    }

    pub fn restart(&mut self) {
        self.ending = None;
        self.mood = Mood::Flight;
    }

    /// Pump the current take and request a fade when its cue changes.
    /// The transport returns true once the next take can start.
    pub fn tick(&mut self, mood: Mood, pump: impl FnOnce(u32, bool) -> bool) {
        if mood != self.mood {
            self.mood = mood;
            match mood {
                Mood::Won => self.ending = Some(VICTORY),
                Mood::Lost => self.ending = Some(HORROR),
                _ => {}
            }
        }
        let take = self.current.unwrap_or_else(|| self.choose());
        self.current = Some(take);
        let theme = take / 2 + 1;
        let change = self.wanted() != if theme <= 6 { 0 } else { theme };
        if pump(take, change) {
            self.current = None;
            if self.ending == Some(theme) {
                self.ending = (theme == VICTORY).then_some(FEDERATION);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(score: &mut Score, mood: Mood, finished: bool) -> (u32, bool) {
        let mut result = None;
        score.tick(mood, |take, fade| {
            result = Some((take / 2 + 1, fade));
            finished
        });
        result.unwrap()
    }

    #[test]
    fn choices_and_priorities() {
        assert_eq!(Mood::for_war(None, (0, 0)), Mood::Flight);
        assert_eq!(Mood::for_war(None, (1, 4)), Mood::Flight);
        assert_eq!(Mood::for_war(None, (1, 5)), Mood::LastStand);
        assert_eq!(Mood::for_war(Some(false), (1, 5)), Mood::Lost);
        assert_eq!(Mood::for_war(Some(true), (1, 5)), Mood::Won);
        let mut score = Score::new(1983);
        let mut takes = [false; 20];
        for _ in 0..64 {
            let mut themes = [false; 6];
            for _ in 0..6 {
                score.tick(Mood::Flight, |take, fade| {
                    assert!(!fade);
                    takes[take as usize] = true;
                    themes[take as usize / 2] = true;
                    true
                });
            }
            assert_eq!(themes, [true; 6]);
            for mood in [Mood::LastStand, Mood::Won, Mood::Won, Mood::Lost] {
                score.tick(mood, |take, fade| {
                    assert!(!fade);
                    takes[take as usize] = true;
                    true
                });
            }
        }
        assert!(takes.into_iter().all(|heard| heard));
    }

    #[test]
    fn automatic_restart_keeps_the_whole_ending() {
        let mut score = Score::new(42);
        assert!(play(&mut score, Mood::Flight, false).0 <= 6);
        assert!(play(&mut score, Mood::LastStand, true).1);
        assert_eq!(play(&mut score, Mood::LastStand, false), (7, false));
        assert_eq!(play(&mut score, Mood::Won, true), (7, true));
        assert_eq!(play(&mut score, Mood::Won, false), (8, false));
        assert_eq!(play(&mut score, Mood::Flight, true), (8, false));
        assert_eq!(play(&mut score, Mood::Flight, true), (9, false));
        assert!(play(&mut score, Mood::Flight, true).0 <= 6);
        assert_eq!(play(&mut score, Mood::Lost, false), (10, false));
        assert_eq!(play(&mut score, Mood::LastStand, true), (10, false));
        assert_eq!(play(&mut score, Mood::LastStand, true), (7, false));
        assert_eq!(play(&mut score, Mood::Won, false), (8, false));
        score.restart();
        assert!(play(&mut score, Mood::Flight, true).1);
    }
}
