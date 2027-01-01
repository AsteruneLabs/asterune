pub fn did_you_mean<'a>(
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let wanted = name.to_ascii_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let budget = (wanted.len() / 3).max(1);
    let mut best: Option<((u8, usize), &'a str)> = None;
    for candidate in candidates {
        if candidate == name {
            continue;
        }
        let lower = candidate.to_ascii_lowercase();
        let score = if lower == wanted {
            (0, 0)
        } else {
            let distance = edit_distance(&wanted, &lower);
            if distance <= budget {
                (1, distance)
            } else if lower.len() >= 3
                && wanted.len() >= 3
                && (wanted.contains(&lower) || lower.contains(&wanted))
            {
                (2, wanted.len().abs_diff(lower.len()))
            } else {
                continue;
            }
        };
        if best.is_none_or(|(held, _)| score < held) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

pub fn did_you_mean_hint<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    did_you_mean(name, candidates)
        .map(|found| format!("; did you mean {found}?"))
        .unwrap_or_default()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let mut before: Vec<usize> = (0..=b.len()).collect();
    let mut previous = before.clone();
    let mut current = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut value = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                value = value.min(before[j - 2] + 1);
            }
            current[j] = value;
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::did_you_mean;

    #[test]
    fn suggestions_match_typos_and_case_variants() {
        let fields = ["Size", "Shape", "Position", "Root", "Seat"];
        assert_eq!(did_you_mean("Szie", fields), Some("Size"));
        assert_eq!(did_you_mean("size", fields), Some("Size"));
        assert_eq!(did_you_mean("Positon", fields), Some("Position"));
        assert_eq!(did_you_mean("RootPart", fields), Some("Root"));
        assert_eq!(did_you_mean("SeatPart", fields), Some("Seat"));
        assert_eq!(did_you_mean("Velocity", fields), None);
        assert_eq!(did_you_mean("", fields), None);
    }
}
