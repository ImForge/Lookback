//! The storage rules, as plain calculations. Nothing here touches the disk,
//! so every case can be tested without real files.

/// The person's storage settings, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// The most that all clips together may use.
    pub max_bytes: u64,
    /// Delete the oldest clips when a new one does not fit.
    pub overwrite_oldest: bool,
    /// Always leave this much of the disk free.
    pub min_free_bytes: u64,
    /// Warn when this much of `max_bytes` is used.
    pub warn_at_percent: u8,
}

/// What the rules need to know about a file in the clips folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stored {
    pub bytes: u64,
    /// Larger is newer.
    pub saved_at: u64,
    /// Favorites, and files that Lookback did not make.
    pub protected: bool,
}

/// How to save a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Positions in the list of clips, oldest first. Empty unless overwriting
    /// is on and needed.
    pub delete: Vec<usize>,
    /// Whether this clip takes the folder past the warning level.
    pub warn: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error(
        "storage is full ({} of {} used); free some space or raise the limit",
        size_text(*used),
        size_text(*max)
    )]
    Full { used: u64, max: u64 },

    #[error(
        "storage is full, and deleting old clips would not free enough because the rest is \
         protected; remove some favorites or raise the limit"
    )]
    Protected,

    #[error("the clip is larger than the whole storage limit of {}", size_text(*max))]
    LargerThanLimit { max: u64 },

    #[error("the disk is nearly full (only {} free)", size_text(*free))]
    DiskNearlyFull { free: u64 },
}

/// Decides if a clip of `bytes` may be saved, and what must go to make room.
///
/// `free` is the space left on the disk. The new clip is always written before
/// old ones are deleted, so that a failed save cannot cost anything. That is
/// why space from deleted clips does not count here.
pub fn decide(rules: &Rules, clips: &[Stored], free: u64, bytes: u64) -> Result<Plan, Refusal> {
    if free < rules.min_free_bytes.saturating_add(bytes) {
        return Err(Refusal::DiskNearlyFull { free });
    }
    if bytes > rules.max_bytes {
        return Err(Refusal::LargerThanLimit {
            max: rules.max_bytes,
        });
    }

    let used: u64 = clips.iter().map(|clip| clip.bytes).sum();
    let fits = |used: u64| used + bytes <= rules.max_bytes;
    let mut left = used;
    let mut delete = Vec::new();
    if !fits(used) {
        if !rules.overwrite_oldest {
            return Err(Refusal::Full {
                used,
                max: rules.max_bytes,
            });
        }
        let mut candidates: Vec<usize> =
            (0..clips.len()).filter(|&i| !clips[i].protected).collect();
        candidates.sort_by_key(|&i| clips[i].saved_at);
        for i in candidates {
            if fits(left) {
                break;
            }
            left -= clips[i].bytes;
            delete.push(i);
        }
        // Check this before anything is deleted. Otherwise clips could be lost
        // without the new one being saved.
        if !fits(left) {
            return Err(Refusal::Protected);
        }
    }

    let level = u128::from(rules.max_bytes) * u128::from(rules.warn_at_percent) / 100;
    let reached = |used: u64| u128::from(used) >= level;
    Ok(Plan {
        delete,
        warn: !reached(used) && reached(left + bytes),
    })
}

/// Such as "4.2 GB", or "870 MB" for less than a gigabyte.
pub fn size_text(bytes: u64) -> String {
    if bytes < 1_000_000_000 {
        format!("{} MB", bytes.div_ceil(1_000_000))
    } else {
        format!("{:.1} GB", bytes as f64 / 1e9)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Rules = Rules {
        max_bytes: 100,
        overwrite_oldest: false,
        min_free_bytes: 20,
        warn_at_percent: 80,
    };
    const OVERWRITE: Rules = Rules {
        overwrite_oldest: true,
        ..RULES
    };
    const PLENTY: u64 = 1_000_000;

    fn clip(bytes: u64, saved_at: u64) -> Stored {
        Stored {
            bytes,
            saved_at,
            protected: false,
        }
    }

    fn favorite(bytes: u64, saved_at: u64) -> Stored {
        Stored {
            protected: true,
            ..clip(bytes, saved_at)
        }
    }

    fn save(delete: &[usize], warn: bool) -> Result<Plan, Refusal> {
        Ok(Plan {
            delete: delete.to_vec(),
            warn,
        })
    }

    #[test]
    fn saves_when_it_fits() {
        for rules in [RULES, OVERWRITE] {
            assert_eq!(decide(&rules, &[], PLENTY, 10), save(&[], false));
            // Exactly full still fits.
            let clips = [clip(90, 1)];
            assert_eq!(decide(&rules, &clips, PLENTY, 10), save(&[], false));
        }
    }

    #[test]
    fn refuses_when_full_and_overwrite_is_off() {
        let full = Refusal::Full { used: 95, max: 100 };
        assert_eq!(decide(&RULES, &[clip(95, 1)], PLENTY, 10), Err(full));
        assert_eq!(
            full.to_string(),
            "storage is full (1 MB of 1 MB used); free some space or raise the limit"
        );
    }

    #[test]
    fn overwrites_oldest_first_and_no_more_than_needed() {
        let clips = [clip(30, 3), clip(30, 1), clip(30, 2)];
        assert_eq!(decide(&OVERWRITE, &clips, PLENTY, 35), save(&[1], false));
        assert_eq!(decide(&OVERWRITE, &clips, PLENTY, 50), save(&[1, 2], false));
    }

    #[test]
    fn never_overwrites_favorites() {
        let clips = [favorite(40, 1), clip(40, 2)];
        assert_eq!(decide(&OVERWRITE, &clips, PLENTY, 50), save(&[1], false));
        // Deleting the other clip would not be enough, so nothing is deleted.
        let refused = Err(Refusal::Protected);
        assert_eq!(decide(&OVERWRITE, &clips, PLENTY, 70), refused);
        assert_eq!(decide(&OVERWRITE, &[favorite(95, 1)], PLENTY, 10), refused);
        // With overwrite off, the message is the normal one.
        let full = Refusal::Full { used: 80, max: 100 };
        assert_eq!(decide(&RULES, &clips, PLENTY, 50), Err(full));
    }

    #[test]
    fn keeps_part_of_the_disk_free() {
        for rules in [RULES, OVERWRITE] {
            assert_eq!(decide(&rules, &[], 30, 10), save(&[], false));
            assert_eq!(
                decide(&rules, &[], 29, 10),
                Err(Refusal::DiskNearlyFull { free: 29 })
            );
        }
    }

    #[test]
    fn a_limit_of_zero_saves_nothing() {
        let rules = Rules {
            max_bytes: 0,
            ..OVERWRITE
        };
        let refused = Err(Refusal::LargerThanLimit { max: 0 });
        assert_eq!(decide(&rules, &[clip(5, 1)], PLENTY, 10), refused);
    }

    #[test]
    fn warns_once_when_passing_the_level() {
        assert_eq!(decide(&RULES, &[clip(69, 1)], PLENTY, 10), save(&[], false));
        assert_eq!(decide(&RULES, &[clip(70, 1)], PLENTY, 10), save(&[], true));
        assert_eq!(decide(&RULES, &[clip(80, 1)], PLENTY, 10), save(&[], false));
    }
}
