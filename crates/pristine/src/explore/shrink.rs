use super::*;

impl Machine<'_> {
    /// Delta-debug chunks, then lower individual choices. Revisit deletions
    /// after a simplification. Every accepted change strictly decreases the
    /// length or the lexicographic sequence and replays the *same* failure.
    pub(super) fn shrink(&self, choices: &mut Vec<usize>, failure: &Failure) -> Reduction {
        let mut reduction = Reduction {
            original: choices.clone(),
            ..Reduction::default()
        };
        let mut steps = 0;
        let mut preserves = |case: &[usize]| {
            steps += case.len() + 1;
            if reduction.attempts >= 512 || steps > 65_536 {
                reduction.limited = true;
                return None;
            }
            reduction.attempts += 1;
            let (_, result) = self.replay(case, false);
            Some(matches!(result,Err(Stop::Fault(ref f)) if f.same(failure)))
        };
        'again: loop {
            let mut width = choices.len();
            while width > 0 {
                for start in (0..choices.len()).step_by(width) {
                    let mut candidate = choices.clone();
                    candidate.drain(start..(start + width).min(choices.len()));
                    match preserves(&candidate) {
                        Some(true) => {
                            *choices = candidate;
                            continue 'again;
                        }
                        Some(false) => (),
                        None => break 'again,
                    }
                }
                if width == 1 {
                    break;
                }
                width = width.div_ceil(2);
            }
            for at in 0..choices.len() {
                for smaller in 0..choices[at] {
                    let mut candidate = choices.clone();
                    candidate[at] = smaller;
                    match preserves(&candidate) {
                        Some(true) => {
                            *choices = candidate;
                            continue 'again;
                        }
                        Some(false) => (),
                        None => break 'again,
                    }
                }
            }
            break;
        }
        reduction
    }
}
