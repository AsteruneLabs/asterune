#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line<'a> {
    Same(&'a str),
    Left(&'a str),
    Right(&'a str),
}

pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

pub fn diff<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Line<'a>> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a_mid, b_mid) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let mut out: Vec<Line<'a>> = a[..prefix].iter().map(|line| Line::Same(line)).collect();
    out.extend(myers(a_mid, b_mid));
    out.extend(a[a.len() - suffix..].iter().map(|line| Line::Same(line)));
    out
}

fn myers<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Line<'a>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    if n == 0 {
        return b.iter().map(|line| Line::Right(line)).collect();
    }
    if m == 0 {
        return a.iter().map(|line| Line::Left(line)).collect();
    }
    let max = n + m;
    let offset = max as usize;
    let mut v = vec![0isize; 2 * max as usize + 2];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    'search: for d in 0..=max {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let index = (k + offset as isize) as usize;
            let mut x = if k == -d || (k != d && v[index - 1] < v[index + 1]) {
                v[index + 1]
            } else {
                v[index - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[index] = x;
            if x >= n && y >= m {
                trace.push(v.clone());
                break 'search;
            }
            k += 2;
        }
    }
    let mut out = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..trace.len() as isize - 1).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let index = (k + offset as isize) as usize;
        let previous_k = if k == -d || (k != d && v[index - 1] < v[index + 1]) {
            k + 1
        } else {
            k - 1
        };
        let previous_x = v[(previous_k + offset as isize) as usize];
        let previous_y = previous_x - previous_k;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            out.push(Line::Same(a[x as usize]));
        }
        if x == previous_x {
            y -= 1;
            out.push(Line::Right(b[y as usize]));
        } else {
            x -= 1;
            out.push(Line::Left(a[x as usize]));
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        out.push(Line::Same(a[x as usize]));
    }
    while x > 0 {
        x -= 1;
        out.push(Line::Left(a[x as usize]));
    }
    while y > 0 {
        y -= 1;
        out.push(Line::Right(b[y as usize]));
    }
    out.reverse();
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Hunk<'a> {
    start: usize,
    end: usize,
    lines: Vec<&'a str>,
}

fn hunks<'a>(base: &[&'a str], side: &[&'a str]) -> Vec<Hunk<'a>> {
    let mut out: Vec<Hunk<'a>> = Vec::new();
    let mut at = 0usize;
    let mut open: Option<Hunk<'a>> = None;
    for line in diff(base, side) {
        match line {
            Line::Same(_) => {
                if let Some(hunk) = open.take() {
                    out.push(hunk);
                }
                at += 1;
            }
            Line::Left(_) => {
                let hunk = open.get_or_insert(Hunk {
                    start: at,
                    end: at,
                    lines: Vec::new(),
                });
                at += 1;
                hunk.end = at;
            }
            Line::Right(text) => {
                open.get_or_insert(Hunk {
                    start: at,
                    end: at,
                    lines: Vec::new(),
                })
                .lines
                .push(text);
            }
        }
    }
    out.extend(open);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    pub text: String,
    pub conflicts: usize,
}

pub const MARK_OURS: &str = "<<<<<<< Studio";
pub const MARK_SPLIT: &str = "=======";
pub const MARK_THEIRS: &str = ">>>>>>> Repository";

pub fn has_markers(text: &str) -> bool {
    let is = |line: &str, mark: &str| {
        line == mark
            || line
                .strip_prefix(mark)
                .is_some_and(|rest| rest.starts_with(' '))
    };
    let mut expect = 0;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        match expect {
            0 if is(line, "<<<<<<<") => expect = 1,
            1 if line == MARK_SPLIT => expect = 2,
            2 if is(line, ">>>>>>>") => return true,
            _ => {}
        }
    }
    false
}

pub fn merge3(base: &str, ours: &str, theirs: &str) -> Merged {
    if ours == theirs {
        return Merged {
            text: ours.to_owned(),
            conflicts: 0,
        };
    }
    if base == ours {
        return Merged {
            text: theirs.to_owned(),
            conflicts: 0,
        };
    }
    if base == theirs {
        return Merged {
            text: ours.to_owned(),
            conflicts: 0,
        };
    }
    let base_lines = lines(base);
    let ours_hunks = hunks(&base_lines, &lines(ours));
    let theirs_hunks = hunks(&base_lines, &lines(theirs));

    let mut text = String::new();
    let mut conflicts = 0;
    let mut at = 0usize;
    let (mut i, mut j) = (0usize, 0usize);
    let ensure_newline = |text: &mut String| {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
    };
    while i < ours_hunks.len() || j < theirs_hunks.len() {
        let next_start = match (ours_hunks.get(i), theirs_hunks.get(j)) {
            (Some(a), Some(b)) => a.start.min(b.start),
            (Some(a), None) => a.start,
            (None, Some(b)) => b.start,
            (None, None) => unreachable!(),
        };
        let mut end = next_start;
        let (first_i, first_j) = (i, j);
        loop {
            let mut grew = false;
            while let Some(hunk) = ours_hunks.get(i)
                && (hunk.start < end
                    || hunk.start == next_start
                    || (hunk.start == end && hunk.start == hunk.end && end > next_start))
            {
                end = end.max(hunk.end);
                i += 1;
                grew = true;
            }
            while let Some(hunk) = theirs_hunks.get(j)
                && (hunk.start < end
                    || hunk.start == next_start
                    || (hunk.start == end && hunk.start == hunk.end && end > next_start))
            {
                end = end.max(hunk.end);
                j += 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }
        for line in &base_lines[at..next_start] {
            text.push_str(line);
        }
        let side = |hunks: &[Hunk<'_>], from: usize, to: usize| -> String {
            let mut out = String::new();
            let mut cursor = next_start;
            for hunk in &hunks[from..to] {
                for line in &base_lines[cursor..hunk.start] {
                    out.push_str(line);
                }
                for line in &hunk.lines {
                    out.push_str(line);
                }
                cursor = hunk.end;
            }
            for line in &base_lines[cursor..end] {
                out.push_str(line);
            }
            out
        };
        let ours_region = side(&ours_hunks, first_i, i);
        let theirs_region = side(&theirs_hunks, first_j, j);
        let touched_ours = i > first_i;
        let touched_theirs = j > first_j;
        if touched_ours && touched_theirs && ours_region != theirs_region {
            conflicts += 1;
            ensure_newline(&mut text);
            text.push_str(MARK_OURS);
            text.push('\n');
            text.push_str(&ours_region);
            ensure_newline(&mut text);
            text.push_str(MARK_SPLIT);
            text.push('\n');
            text.push_str(&theirs_region);
            ensure_newline(&mut text);
            text.push_str(MARK_THEIRS);
            text.push('\n');
        } else if touched_ours {
            text.push_str(&ours_region);
        } else {
            text.push_str(&theirs_region);
        }
        at = end;
    }
    for line in &base_lines[at..] {
        text.push_str(line);
    }
    Merged { text, conflicts }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(lines: &[Line<'_>]) -> (String, String) {
        let mut left = String::new();
        let mut right = String::new();
        for line in lines {
            match line {
                Line::Same(text) => {
                    left.push_str(text);
                    right.push_str(text);
                }
                Line::Left(text) => left.push_str(text),
                Line::Right(text) => right.push_str(text),
            }
        }
        (left, right)
    }

    #[test]
    fn diff_round_trip() {
        let a = "one\ntwo\nthree\nfour\nfive\n";
        let b = "zero\none\nthree\nfour and a bit\nfive\nsix";
        let d = diff(&lines(a), &lines(b));
        assert_eq!(apply(&d), (a.to_owned(), b.to_owned()));
        assert!(d.contains(&Line::Left("two\n")));
        assert!(d.contains(&Line::Right("zero\n")));
        let empty = diff(&lines(""), &lines("x\n"));
        assert_eq!(apply(&empty), (String::new(), "x\n".to_owned()));
    }

    #[test]
    fn merge3_separate_changes() {
        let base = "local a = 1\nlocal b = 2\nlocal c = 3\nlocal d = 4\n";
        let ours = "local a = 10\nlocal b = 2\nlocal c = 3\nlocal d = 4\n";
        let theirs = "local a = 1\nlocal b = 2\nlocal c = 3\nlocal d = 40\nlocal e = 5\n";
        let merged = merge3(base, ours, theirs);
        assert_eq!(merged.conflicts, 0);
        assert_eq!(
            merged.text,
            "local a = 10\nlocal b = 2\nlocal c = 3\nlocal d = 40\nlocal e = 5\n"
        );
    }

    #[test]
    fn merge3_conflict_marked() {
        let base = "print(1)\nprint(2)\nprint(3)\n";
        let ours = "print(1)\nprint('studio')\nprint(3)\n";
        let theirs = "print(1)\nprint('editor')\nprint(3)\n";
        let merged = merge3(base, ours, theirs);
        assert_eq!(merged.conflicts, 1);
        assert_eq!(
            merged.text,
            "print(1)\n<<<<<<< Studio\nprint('studio')\n=======\nprint('editor')\n>>>>>>> Repository\nprint(3)\n"
        );
        assert!(has_markers(&merged.text));
        let same = merge3(base, ours, ours);
        assert_eq!(same.conflicts, 0);
        assert_eq!(same.text, ours);
    }

    #[test]
    fn merge3_insertion_conflicts() {
        let base = "a\nb\nc\n";
        let at_top = merge3(base, "x\na\nb\nc\n", "a\nb\nc\ny\n");
        assert_eq!(at_top.conflicts, 0);
        assert_eq!(at_top.text, "x\na\nb\nc\ny\n");
        let same_place = merge3(base, "a\nx\nb\nc\n", "a\ny\nb\nc\n");
        assert_eq!(same_place.conflicts, 1, "{}", same_place.text);
    }
}
