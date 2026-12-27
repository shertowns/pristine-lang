//! Optional permutations of a virtual scheduler's ready batch. A choice can
//! never advance time or run a callback that was not ready at the boundary.
use super::*;
use serde::Serialize;

pub const MAX_CHOICES: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub enum Schedule<'a> {
    Seed(u64),
    /// A zero-based offset into the remaining turns. Use FIFO for the tail.
    Prefix(&'a [usize]),
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trace {
    pub widths: Vec<usize>,
    pub choices: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<&'static str>,
}

pub(crate) struct Driver {
    word: u32,
    prefix: Option<Vec<usize>>,
    trace: Trace,
    limited: bool,
}

impl Schedule<'_> {
    // SplitMix folds the full CLI seed into a nonzero xorshift32 state.
    // Send that word to Luau, avoiding any conversion of u64 through double.
    fn word(self) -> u32 {
        match self {
            Self::Seed(seed) => (property::Random(seed).next() as u32).max(1),
            Self::Prefix(_) => 0,
        }
    }

    pub(crate) fn driver(self) -> Driver {
        let prefix = match self {
            Self::Seed(_) => None,
            Self::Prefix(choices) => Some(choices.to_vec()),
        };
        Driver {
            word: self.word(),
            prefix,
            trace: Trace::default(),
            limited: false,
        }
    }

    pub(crate) fn emit(self, out: &mut String, has_host: bool) -> Result<()> {
        use std::fmt::Write;
        let prefix = match self {
            Self::Seed(_) => "nil".to_owned(),
            Self::Prefix(indices) => {
                if indices.len() > MAX_CHOICES || indices.iter().any(|i| *i > MAX_CHOICES) {
                    return Err(error(
                        "E0254",
                        Span { start: 0, end: 0 },
                        "schedule outside supported bounds",
                    ));
                }
                format!(
                    "{{{}}}",
                    indices
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        };
        out.push_str(include_str!("schedule.luau"));
        writeln!(
            out,
            "local __pr_order = __pr_schedule({}, {prefix}, {MAX_CHOICES})",
            self.word()
        )
        .unwrap();
        if has_host {
            out.push_str("task_state.orderBatch = __pr_order.batch\n")
        }
        Ok(())
    }

    /// Check the emitted runner's choices and widths while decoding. Missing,
    /// extra and reordered records must never be treated as a successful run.
    pub fn from_lune(self, text: &str) -> Option<Trace> {
        let mut driver = self.driver();
        let limited = text.ends_with('!');
        let entries = text.strip_suffix('!').unwrap_or(text);
        let mut prev = 0;
        if !entries.is_empty() {
            for pair in entries.split(',') {
                let (w, c) = pair.split_once('/')?;
                let width = w.parse::<usize>().ok()?;
                if !(2..=MAX_CHOICES + 1).contains(&width)
                    || w != width.to_string()
                    || prev > 2 && width != prev - 1
                    || driver.trace.widths.len() >= MAX_CHOICES
                {
                    return None;
                }
                let choice = driver.choose(width)?;
                if choice.to_string() != c {
                    return None;
                }
                prev = width;
            }
        }
        if limited {
            driver.trace.issue.get_or_insert("schedule_limit");
        } else if prev > 2 {
            return None;
        }
        Some(driver.finish())
    }
}

impl Driver {
    fn choose(&mut self, width: usize) -> Option<usize> {
        let i = self.trace.choices.len();
        if i >= MAX_CHOICES || width > MAX_CHOICES + 1 {
            self.limited = true;
            self.trace.issue.get_or_insert("schedule_limit");
            return None;
        }
        let choice = if let Some(prefix) = &self.prefix {
            prefix.get(i).copied().unwrap_or(0)
        } else {
            let mut x = self.word;
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            self.word = x;
            x as usize % width
        };
        let choice = if choice >= width {
            self.trace.issue.get_or_insert("unavailable_turn");
            0
        } else {
            choice
        };
        self.trace.widths.push(width);
        self.trace.choices.push(choice);
        Some(choice)
    }

    pub(crate) fn reorder<T>(&mut self, ready: &mut std::collections::VecDeque<T>) {
        // A previous invalid prefix may have priority as the reported issue.
        // Once the cap is reached, both backends leave every later batch FIFO.
        if self.limited {
            return;
        }
        let batch = ready.make_contiguous();
        for first in 0..batch.len().saturating_sub(1) {
            let Some(i) = self.choose(batch.len() - first) else {
                break;
            };
            // Preserve the relative FIFO order of every unselected turn.
            if i > 0 {
                batch[first..=first + i].rotate_right(1)
            }
        }
    }

    pub(crate) fn finish(mut self) -> Trace {
        if self
            .prefix
            .as_ref()
            .is_some_and(|p| p.len() > self.trace.choices.len())
        {
            self.trace.issue.get_or_insert("unused_turns");
        }
        self.trace
    }
}
