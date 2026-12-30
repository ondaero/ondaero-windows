// SPDX-License-Identifier: GPL-3.0-or-later

//! The order made by hand (ondaero-hub's docs/task-order.md). A place is a text compared byte by byte; a task nobody
//! moved has the place its creation time gives it, so moving one never changes another.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// The hub keeps no longer ones.
const RANK_MAX: usize = 200;

/// Where a task is that nobody moved: after everything made before it.
pub fn born_at(ms: i64, id: &str) -> String {
    let id: String = id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    format!("{:013}{id}V", ms.max(0))
}

fn digit(byte: u8) -> usize {
    DIGITS.iter().position(|d| *d == byte).unwrap_or(0)
}

/// The short text halfway between `a` and `b` (`None`: no end); `a < b`, neither ends in `0`.
fn middle(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
    if let Some(b) = b {
        let same = (0..b.len())
            .take_while(|&i| a.get(i).copied().unwrap_or(b'0') == b[i])
            .count();
        if same > 0 {
            let mut out = b[..same].to_vec();
            out.extend(middle(a.get(same..).unwrap_or_default(), Some(&b[same..])));
            return out;
        }
    }
    let low = a.first().map_or(0, |d| digit(*d));
    let high = b.map_or(DIGITS.len(), |b| b.first().map_or(0, |d| digit(*d)));
    if high > low + 1 {
        return vec![DIGITS[(low + high).div_ceil(2)]];
    }
    if let Some(b) = b
        && b.len() > 1
    {
        return vec![b[0]];
    }
    let mut out = vec![DIGITS[low]];
    out.extend(middle(a.get(1..).unwrap_or_default(), None));
    out
}

/// A place between two; `salt` keeps two people who fill one gap at once apart.
fn between(a: Option<&str>, b: Option<&str>, salt: usize) -> String {
    let b = b.map(str::as_bytes);
    let found = middle(a.unwrap_or_default().as_bytes(), b);
    let salt = [DIGITS[salt % 62], DIGITS[1 + salt / 62 % 61]];
    let mut base = found.clone();
    // Right below `b` the salt may not fit: further up from there until it does.
    while base.len() + salt.len() <= RANK_MAX {
        let mut salted = base.clone();
        salted.extend(salt);
        if b.is_none_or(|b| salted.as_slice() < b) {
            return String::from_utf8(salted).unwrap_or_default();
        }
        base = middle(&base, b);
    }
    String::from_utf8(found).unwrap_or_default()
}

/// The place right after `prev`, else right before `next` (the neighbours on the screen). `all` is the whole order
/// (id, place) without the moved task, those a filter hides too. `last`: the place a task made now would have.
pub fn place_for(
    all: &[(u32, String)],
    prev: Option<u32>,
    next: Option<u32>,
    last: String,
    salt: usize,
) -> Option<String> {
    let by = prev.or(next)?;
    let at = all.iter().position(|(id, _)| *id == by)?;
    let key = all[at].1.as_str();
    if prev.is_none() {
        let before = all[..at].iter().rev().find(|(_, k)| k.as_str() < key);
        return Some(between(before.map(|(_, k)| k.as_str()), Some(key), salt));
    }
    match all[at + 1..].iter().find(|(_, k)| k.as_str() > key) {
        Some((_, after)) => Some(between(Some(key), Some(after), salt)),
        None if last.as_str() > key => Some(last),
        None => Some(format!("{key}V")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_always_found_between_its_neighbours() {
        let last = || born_at(9, "z");
        let mut all: Vec<(u32, String)> = (1..=2)
            .map(|n| (n, born_at(i64::from(n), &format!("task-{n}"))))
            .collect();
        // One gap filled again and again, from either side, and the top.
        for n in 3..60 {
            let (prev, next) = match n % 3 {
                0 => (None, Some(all[0].0)),
                1 => (Some(all[0].0), Some(all[1].0)),
                _ => (Some(all[1].0), None),
            };
            let at = usize::from(prev.is_some()) + usize::from(next.is_none());
            let rank = place_for(&all, prev, next, last(), n as usize * 997).unwrap();
            assert!(rank.len() <= RANK_MAX && !rank.ends_with('0'), "{rank}");
            assert!(at == 0 || all[at - 1].1 < rank, "{rank}");
            assert!(at == all.len() || rank < all[at].1, "{rank}");
            all.insert(at, (n, rank));
        }
        assert_eq!(place_for(&all, None, None, last(), 1), None);
        // At the end: where a task made now would be, so later ones still come after it.
        let end = all.last().unwrap().0;
        assert_eq!(place_for(&all, Some(end), None, last(), 1), Some(last()));
    }
}
