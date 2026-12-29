// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The world clocks' cities a person picks in Settings: looked for by name, in English or Russian, among Windows' own
//! (one per time zone and country) and some large ones it has no zone named after.

use serde::{Deserialize, Serialize};

/// The most cities picked, and how many of them the closed island shows.
pub const MOST: usize = 8;
pub const IN_ISLAND: usize = 3;
/// The most found cities listed.
pub const FOUND: usize = 5;

/// A city picked: its English name (shown in the language chosen), and its time zone ("Europe/Kyiv").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CityClock {
    pub name: String,
    pub zone: String,
}

/// A city there is to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub en: String,
    pub ru: String,
    pub zone: String,
}

impl Place {
    pub fn clock(&self) -> CityClock {
        CityClock {
            name: self.en.clone(),
            zone: self.zone.clone(),
        }
    }
}

/// Large cities no time zone is named after, and those whose name Windows may still spell the old way.
const LARGE: &[(&str, &str, &str)] = &[
    ("Kyiv", "Киев", "Europe/Kyiv"),
    ("Kharkiv", "Харьков", "Europe/Kyiv"),
    ("Odesa", "Одесса", "Europe/Kyiv"),
    ("Dnipro", "Днепр", "Europe/Kyiv"),
    ("Lviv", "Львов", "Europe/Kyiv"),
    ("Saint Petersburg", "Санкт-Петербург", "Europe/Moscow"),
    ("Kazan", "Казань", "Europe/Moscow"),
    ("Astana", "Астана", "Asia/Almaty"),
    ("Krakow", "Краков", "Europe/Warsaw"),
    ("Wroclaw", "Вроцлав", "Europe/Warsaw"),
    ("Munich", "Мюнхен", "Europe/Berlin"),
    ("Hamburg", "Гамбург", "Europe/Berlin"),
    ("Frankfurt", "Франкфурт", "Europe/Berlin"),
    ("Cologne", "Кёльн", "Europe/Berlin"),
    ("Geneva", "Женева", "Europe/Zurich"),
    ("Milan", "Милан", "Europe/Rome"),
    ("Venice", "Венеция", "Europe/Rome"),
    ("Barcelona", "Барселона", "Europe/Madrid"),
    ("Valencia", "Валенсия", "Europe/Madrid"),
    ("Porto", "Порту", "Europe/Lisbon"),
    ("Lyon", "Лион", "Europe/Paris"),
    ("Nice", "Ницца", "Europe/Paris"),
    ("Rotterdam", "Роттердам", "Europe/Amsterdam"),
    ("Manchester", "Манчестер", "Europe/London"),
    ("Edinburgh", "Эдинбург", "Europe/London"),
    ("Ankara", "Анкара", "Europe/Istanbul"),
    ("Antalya", "Анталья", "Europe/Istanbul"),
    ("Tel Aviv", "Тель-Авив", "Asia/Jerusalem"),
    ("Haifa", "Хайфа", "Asia/Jerusalem"),
    ("Abu Dhabi", "Абу-Даби", "Asia/Dubai"),
    ("Mumbai", "Мумбаи", "Asia/Kolkata"),
    ("New Delhi", "Нью-Дели", "Asia/Kolkata"),
    ("Bangalore", "Бангалор", "Asia/Kolkata"),
    ("Beijing", "Пекин", "Asia/Shanghai"),
    ("Shenzhen", "Шэньчжэнь", "Asia/Shanghai"),
    ("Guangzhou", "Гуанчжоу", "Asia/Shanghai"),
    ("Hanoi", "Ханой", "Asia/Bangkok"),
    ("Phuket", "Пхукет", "Asia/Bangkok"),
    ("Bali", "Бали", "Asia/Makassar"),
    ("Osaka", "Осака", "Asia/Tokyo"),
    ("Busan", "Пусан", "Asia/Seoul"),
    ("Canberra", "Канберра", "Australia/Sydney"),
    ("Wellington", "Веллингтон", "Pacific/Auckland"),
    ("Washington", "Вашингтон", "America/New_York"),
    ("Boston", "Бостон", "America/New_York"),
    ("Miami", "Майами", "America/New_York"),
    ("Philadelphia", "Филадельфия", "America/New_York"),
    ("Atlanta", "Атланта", "America/New_York"),
    ("Orlando", "Орландо", "America/New_York"),
    ("Dallas", "Даллас", "America/Chicago"),
    ("Houston", "Хьюстон", "America/Chicago"),
    ("Austin", "Остин", "America/Chicago"),
    ("Minneapolis", "Миннеаполис", "America/Chicago"),
    ("San Francisco", "Сан-Франциско", "America/Los_Angeles"),
    ("Seattle", "Сиэтл", "America/Los_Angeles"),
    ("San Diego", "Сан-Диего", "America/Los_Angeles"),
    ("Las Vegas", "Лас-Вегас", "America/Los_Angeles"),
    ("Montreal", "Монреаль", "America/Toronto"),
    ("Ottawa", "Оттава", "America/Toronto"),
    ("Calgary", "Калгари", "America/Edmonton"),
    ("Rio de Janeiro", "Рио-де-Жанейро", "America/Sao_Paulo"),
    ("Brasilia", "Бразилиа", "America/Sao_Paulo"),
    ("Cape Town", "Кейптаун", "Africa/Johannesburg"),
];

/// `LARGE`, then those of `own` (Windows') that are not there by either name, by their English names.
pub fn places(own: Vec<Place>) -> Vec<Place> {
    let mut all: Vec<Place> = LARGE
        .iter()
        .map(|&(en, ru, zone)| Place {
            en: en.into(),
            ru: ru.into(),
            zone: zone.into(),
        })
        .collect();
    for place in own {
        let known = |other: &Place| plain(&other.en) == plain(&place.en) || other.ru == place.ru;
        if !place.en.trim().is_empty() && !all.iter().any(known) {
            all.push(place);
        }
    }
    all.sort_by(|a, b| a.en.cmp(&b.en));
    all
}

/// A name as it is looked for: small letters, "ё" as "е", marks as spaces.
fn plain(name: &str) -> String {
    let small: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'ё' => 'е',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    small.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The cities whose name, in either language, starts as `typed`; then those with a later word that does. FOUND at most.
pub fn search<'a>(places: &'a [Place], typed: &str) -> Vec<&'a Place> {
    let typed = plain(typed);
    if typed.is_empty() {
        return Vec::new();
    }
    let rank = |place: &Place| {
        [&place.en, &place.ru]
            .into_iter()
            .filter_map(|name| {
                let name = plain(name);
                if name.starts_with(&typed) {
                    Some(0)
                } else {
                    name.contains(&format!(" {typed}")).then_some(1)
                }
            })
            .min()
    };
    let mut found: Vec<(u8, &Place)> = places
        .iter()
        .filter_map(|place| rank(place).map(|rank| (rank, place)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found
        .into_iter()
        .take(FOUND)
        .map(|(_, place)| place)
        .collect()
}

/// How far a city's clock is from the one here (minutes), in words.
pub fn ahead_words(minutes: i64) -> String {
    let abs = minutes.abs();
    let hours = if abs % 60 == 0 {
        format!("{}", abs / 60)
    } else {
        format!("{}:{:02}", abs / 60, abs % 60)
    };
    match minutes {
        0 => "The same time as here".into(),
        1.. => format!("{hours} h ahead of here"),
        _ => format!("{hours} h behind here"),
    }
}

/// `clocks` with the one at `place` moved a place up (`step` -1) or down (1); as they are past either end.
pub fn moved(clocks: &[CityClock], place: usize, step: i32) -> Vec<CityClock> {
    let mut next = clocks.to_vec();
    if let Some(to) = place
        .checked_add_signed(step as isize)
        .filter(|to| *to < next.len() && place < next.len())
    {
        next.swap(place, to);
    }
    next
}

/// Every city there is to pick.
pub fn all() -> &'static [Place] {
    static ALL: std::sync::OnceLock<Vec<Place>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        #[cfg(windows)]
        let own = crate::win::zone_places();
        #[cfg(not(windows))]
        let own = Vec::new();
        places(own)
    })
}

/// The name of a city picked, in the language chosen.
pub fn shown_name(clock: &CityClock) -> &str {
    #[cfg(windows)]
    if crate::win::russian()
        && let Some(place) = all()
            .iter()
            .find(|place| place.en == clock.name && place.zone == clock.zone)
    {
        return &place.ru;
    }
    &clock.name
}

/// How far a zone's clocks are ahead of here now, in minutes (None: no such zone).
pub fn minutes_ahead(zone: &str) -> Option<i64> {
    #[cfg(windows)]
    return crate::win::minutes_ahead(zone);
    #[cfg(not(windows))]
    {
        let _ = zone;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(typed: &str) -> Vec<String> {
        let all = places(vec![
            Place {
                en: "Kiev".into(),
                ru: "Киев".into(),
                zone: "Europe/Kiev".into(),
            },
            Place {
                en: "New York".into(),
                ru: "Нью-Йорк".into(),
                zone: "America/New_York".into(),
            },
        ]);
        search(&all, typed)
            .iter()
            .map(|place| place.en.clone())
            .collect()
    }

    #[test]
    fn a_city_is_found_by_either_name_once() {
        assert_eq!(names("киев"), ["Kyiv"]);
        assert_eq!(names("KYI"), ["Kyiv"]);
        assert_eq!(names("нью йорк"), ["New York"]);
        assert_eq!(names("new y"), ["New York"]);
        // A later word, after the names that start so.
        assert_eq!(names("йорк"), ["New York"]);
        assert_eq!(names("кельн"), ["Cologne"]);
        assert!(names("  ").is_empty() && names("zzz").is_empty());
        assert_eq!(names("s").len(), FOUND);
    }

    #[test]
    fn a_clock_moves_within_the_list_only() {
        let clock = |name: &str| CityClock {
            name: name.into(),
            zone: String::new(),
        };
        let list = [clock("a"), clock("b")];
        assert_eq!(moved(&list, 1, -1), [clock("b"), clock("a")]);
        assert_eq!(moved(&list, 0, -1), list);
        assert_eq!(moved(&list, 1, 1), list);
        assert_eq!(moved(&list, 5, -1), list);
    }

    #[test]
    fn how_far_in_words() {
        assert_eq!(ahead_words(0), "The same time as here");
        assert_eq!(ahead_words(420), "7 h ahead of here");
        assert_eq!(ahead_words(-420), "7 h behind here");
        assert_eq!(ahead_words(330), "5:30 h ahead of here");
    }
}
