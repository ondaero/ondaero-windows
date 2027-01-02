// SPDX-License-Identifier: GPL-3.0-or-later

//! Isle in Russian: each line Isle draws is looked up as it is made into text, while Windows' display language is
//! Russian. Whole lines first, then a known start ("Updated 14:32"), then lines made only of dates' words.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use windows::Win32::Globalization::GetUserDefaultUILanguage;

/// LANG_RUSSIAN, the display language's primary part.
const LANG_RUSSIAN: u16 = 0x19;

/// The language chosen in Settings: 0 as Windows, 1 English, 2 Russian.
static CHOSEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Settings' Language, from now on (whoever draws next draws in it).
pub fn choose(language: crate::settings::Language) {
    CHOSEN.store(code(language), std::sync::atomic::Ordering::Relaxed);
}

/// A language as `CHOSEN` keeps it.
fn code(language: crate::settings::Language) -> u8 {
    match language {
        crate::settings::Language::System => 0,
        crate::settings::Language::English => 1,
        crate::settings::Language::Russian => 2,
    }
}

/// Whether Ondaero's words are in Russian now: as chosen in Settings, else as Windows' display language.
pub fn on() -> bool {
    russian(CHOSEN.load(std::sync::atomic::Ordering::Relaxed), || {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            if let Ok(forced) = std::env::var("ISLE_LANG") {
                return forced.eq_ignore_ascii_case("ru");
            }
            unsafe { GetUserDefaultUILanguage() & 0x3ff == LANG_RUSSIAN }
        })
    })
}

/// Russian or not for the language chosen (`code`): English and Russian as chosen; System as `system` says
/// (Windows' display language), asked only then.
fn russian(chosen: u8, system: impl FnOnce() -> bool) -> bool {
    match chosen {
        1 => false,
        2 => true,
        _ => system(),
    }
}

fn lines() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| LINES.iter().copied().collect())
}

fn words() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| DATE_WORDS.iter().copied().collect())
}

/// `text` as Isle shows it in Russian; as it is where there is no translation.
/// Before a person's own words (a task's name, a comment): they are drawn as written, never translated. A word
/// joiner, which nobody types; `tr` takes it out again.
const OWN: char = '\u{2060}';

/// A person's own words, to be drawn as they are: a task called "Home" stays "Home".
pub fn own(words: &str) -> String {
    format!("{OWN}{words}")
}

/// Words as the person wrote them, without the mark of `own`.
pub fn bare(text: &str) -> String {
    text.replace(OWN, "")
}

/// A list's name: Ondaero's own first lists in the language now, a person's as written.
pub fn list_name(name: &str) -> String {
    match name {
        "Tasks" | "Personal" | crate::planner::KEPT_LIST => tr(name).into_owned(),
        _ => own(name),
    }
}

pub fn tr(text: &str) -> Cow<'_, str> {
    if let Some(words) = text.strip_prefix(OWN)
        && !words.contains(OWN)
    {
        return Cow::Borrowed(words);
    }
    if text.contains(OWN) {
        return Cow::Owned(text.replace(OWN, ""));
    }
    if !on() || text.is_empty() {
        return Cow::Borrowed(text);
    }
    if let Some(found) = lines().get(text) {
        return Cow::Borrowed(found);
    }
    for (english, russian) in PATTERNS {
        if let Some(found) = fill(text, english, russian) {
            return Cow::Owned(found);
        }
    }
    for (start, russian) in STARTS {
        if let Some(rest) = text.strip_prefix(start)
            && !rest.is_empty()
        {
            let rest = match lines().get(rest) {
                Some(found) => Cow::Borrowed(*found),
                None if rest.starts_with("last online ") => tr(rest),
                None if rest.starts_with("member \u{2022} last online ") => Cow::Owned(format!(
                    "участник \u{2022} {}",
                    tr(&rest["member \u{2022} ".len()..])
                )),
                None => Cow::Borrowed(rest),
            };
            return Cow::Owned(format!("{russian}{rest}"));
        }
    }
    if let Some(time) = text.strip_prefix("resets in ").and_then(span) {
        return Cow::Owned(format!("сброс через {time}"));
    }
    if let Some(day) = text.strip_prefix("last online ") {
        return Cow::Owned(format!("последний раз в сети {}", tr(day)));
    }
    if let Some(time) = span(text) {
        return Cow::Owned(time);
    }
    // The time in the apps: "2h 5m today".
    for (end, russian) in [
        (" today", "сегодня"),
        (" in 7 days", "за 7 дней"),
        (" in 30 days", "за 30 дней"),
    ] {
        if let Some(time) = text.strip_suffix(end).and_then(span) {
            return Cow::Owned(format!("{time} {russian}"));
        }
    }
    // A size or a speed: "3.4 MB of 12 MB \u{b7} 2.1 MB/s".
    if let Some(size) = size(text) {
        return Cow::Owned(size);
    }
    // A date or a time: every word a day's or month's name, or digits and marks.
    let parts: Vec<&str> = text.split(' ').collect();
    let mut any = false;
    let mut out = Vec::with_capacity(parts.len());
    for part in &parts {
        let (word, tail) = match part.find([',', '.']) {
            Some(at) if at > 0 => part.split_at(at),
            _ => (*part, ""),
        };
        // "29 December" is a day of it: "29 декабря".
        let of_day = out
            .last()
            .is_some_and(|before: &String| before.len() <= 2 && before.parse::<u8>().is_ok());
        if let Some(russian) = of_day.then(|| of_month(word)).flatten() {
            any = true;
            out.push(format!("{russian}{tail}"));
        } else if let Some(russian) = words().get(word) {
            any = true;
            out.push(format!("{russian}{tail}"));
        } else if part
            .chars()
            .all(|c| c.is_ascii_digit() || ":.,-–/•·".contains(c))
        {
            out.push((*part).to_owned());
        } else {
            return Cow::Borrowed(text);
        }
    }
    if any {
        Cow::Owned(out.join(" "))
    } else {
        Cow::Borrowed(text)
    }
}

/// A file's size, how much of it has come and how fast, in Russian; none if `text` isn't one.
fn size(text: &str) -> Option<String> {
    let mut any = false;
    let parts: Option<Vec<&str>> = text
        .split(' ')
        .map(|part| {
            let unit = match part {
                "B" => "Б",
                "KB" => "КБ",
                "MB" => "МБ",
                "GB" => "ГБ",
                "TB" => "ТБ",
                "B/s" => "Б/с",
                "KB/s" => "КБ/с",
                "MB/s" => "МБ/с",
                "GB/s" => "ГБ/с",
                "of" => return Some("из"),
                "\u{b7}" => return Some(part),
                _ => {
                    let number = part.strip_suffix('%').unwrap_or(part);
                    return number.parse::<f64>().is_ok().then_some(part);
                }
            };
            any = true;
            Some(unit)
        })
        .collect();
    parts.filter(|_| any).map(|parts| parts.join(" "))
}

/// A length of time ("6d 3h", "20m") in Russian; none if `text` isn't one.
fn span(text: &str) -> Option<String> {
    let parts: Option<Vec<String>> = text
        .split(' ')
        .map(|part| {
            let (number, unit) = part.split_at_checked(part.len().checked_sub(1)?)?;
            number.parse::<u32>().ok()?;
            let unit = match unit {
                "d" => "д",
                "h" => "ч",
                "m" => "мин",
                _ => return None,
            };
            Some(format!("{number} {unit}"))
        })
        .collect();
    parts.map(|parts| parts.join(" "))
}

/// A month's full name as it follows its day's number.
fn of_month(word: &str) -> Option<&'static str> {
    Some(match word {
        "January" => "января",
        "February" => "февраля",
        "March" => "марта",
        "April" => "апреля",
        "May" => "мая",
        "June" => "июня",
        "July" => "июля",
        "August" => "августа",
        "September" => "сентября",
        "October" => "октября",
        "November" => "ноября",
        "December" => "декабря",
        _ => return None,
    })
}

/// `text` as `english` with its `{}` filled in, given as `russian` with the same filled in the same order (a name, a
/// number); none if `text` isn't of that form. A filled-in part is never empty.
fn fill(text: &str, english: &str, russian: &str) -> Option<String> {
    let parts: Vec<&str> = english.split("{}").collect();
    let mut rest = text.strip_prefix(parts[0])?;
    let mut values = Vec::new();
    for (i, part) in parts.iter().enumerate().skip(1) {
        let value = if i == parts.len() - 1 {
            let value = rest.strip_suffix(part)?;
            rest = "";
            value
        } else {
            let at = rest.find(part)?;
            let value = &rest[..at];
            rest = &rest[at + part.len()..];
            value
        };
        if value.is_empty() {
            return None;
        }
        values.push(value);
    }
    let mut out = String::new();
    let mut values = values.into_iter();
    for (i, part) in russian.split("{}").enumerate() {
        if i > 0 {
            out.push_str(values.next()?);
        }
        out.push_str(part);
    }
    Some(out)
}

/// Lines with a name or number in them: `{}` stands for each, in the same order in both.
const PATTERNS: &[(&str, &str)] = &[
    (
        "Couldn\u{2019}t turn on {} alerts",
        "Не удалось включить уведомления {}",
    ),
    ("Using {} for now", "Пока отвечает {}"),
    ("Enjoy a {}-minute break", "Перерыв, минут: {}"),
    ("From Codex, {}", "Из Codex, {}"),
    (
        "Couldn\u{2019}t start sharing: {}",
        "Не удалось начать передачу: {}",
    ),
    (
        "Ports {}\u{2013}{} are all in use \u{b7} try again later",
        "Порты {}–{} заняты · попробуйте позже",
    ),
    ("Allow {} \u{2014} code {}?", "Разрешить {} — код {}?"),
    ("Allow {}?", "Разрешить {}?"),
    (
        "Ondaero {} didn\u{2019}t install: {}",
        "Ondaero {} не установилась: {}",
    ),
    (
        "Ondaero couldn\u{2019}t change {}\u{2019}s settings. Try again.",
        "Не удалось изменить настройки {}. Попробуйте ещё раз.",
    ),
    (
        "Couldn\u{2019}t list {}\u{2019}s models",
        "Не удалось получить список моделей {}",
    ),
    ("+{} more", "Ещё {}"),
    ("Show less", "Свернуть"),
    ("{} is no longer connected", "{}: больше не подключено"),
    ("\u{2713} {} disconnected", "\u{2713} {}: отключено"),
    (
        "{} \u{b7} {} \u{b7} away",
        "{} \u{b7} {} \u{b7} сейчас не рядом",
    ),
    ("{} is connected", "{}: подключено"),
    (
        "Sign in to {} to choose from your plan\u{2019}s models",
        "Войдите в {}, чтобы выбрать модель из вашего тарифа",
    ),
    ("Ondaero {} for Windows", "Ondaero {} для Windows"),
    (
        "{} already sends its alerts to another app.",
        "{} уже отправляет оповещения другому приложению.",
    ),
    (
        "{}\u{2019}s settings file has a mistake. Ondaero connects once it is fixed.",
        "В файле настроек {} ошибка. Ondaero подключится, когда её исправят.",
    ),
    (
        "Ondaero couldn\u{2019}t change {}\u{2019}s settings. It tries again when they change.",
        "Не удалось изменить настройки {}. Ondaero попробует снова, когда они изменятся.",
    ),
    ("Updating to Ondaero {}…", "Обновляю Ondaero до {}…"),
    (
        "Couldn’t update to Ondaero {}",
        "Не удалось обновить Ondaero до {}",
    ),
    ("Ondaero {} is out", "Вышла Ondaero {}"),
    ("Ondaero {} didn’t install", "Ondaero {} не установилась"),
    (
        "GitHub limits how often it is asked from one network, and this one reached it. Try again in {} minutes",
        "GitHub ограничивает частоту запросов из одной сети. Попробуйте через {} мин",
    ),
    // What the assistant is doing.
    ("Searching the web for “{}”…", "Ищу в интернете: “{}”…"),
    (
        "Searching your files for “{}”…",
        "Ищу в ваших файлах: “{}”…",
    ),
    ("Searching {} for “{}”…", "Ищу в папке {}: “{}”…"),
    ("Looking for an app for “{}”…", "Ищу приложение: “{}”…"),
    ("Looking in {}…", "Смотрю папку {}…"),
    ("Reading {}…", "Читаю {}…"),
    ("Waiting for you: {}…", "Жду вас: {}…"),
    ("Running: {}…", "Выполняю: {}…"),
    ("{} took too long", "{}: слишком долго нет ответа"),
    ("{} isn’t installed", "{} не установлен"),
    (
        "Open a terminal, type “{}” to sign in, then ask again.",
        "Откройте терминал, введите “{}”, чтобы войти, и спросите снова.",
    ),
    // A device's battery.
    ("Charge as of {} min ago", "Заряд {} мин назад"),
    ("Charge as of {} h ago", "Заряд {} ч назад"),
    ("{} min ago \u{b7} {}%", "{} мин назад \u{b7} {}%"),
    ("{} h ago \u{b7} {}%", "{} ч назад \u{b7} {}%"),
    ("Charging \u{b7} {}%", "Заряжается \u{b7} {}%"),
    (
        "{} of {} \u{b7} click to copy, \u{2193} to save, or drag out",
        "{} из {} \u{b7} щелчок \u{2014} копия, \u{2193} \u{2014} в «Загрузки»",
    ),
    (
        "{} of {} \u{b7} click to copy, or drag into any app",
        "{} из {} \u{b7} щелчок \u{2014} копия, или перетащите",
    ),
    (
        "click to copy, \u{2193} to save, or drag out",
        "щелчок \u{2014} копия, \u{2193} \u{2014} в «Загрузки»",
    ),
    (
        "Added \u{b7} click to copy",
        "Добавлено \u{b7} щелчок \u{2014} копия",
    ),
    (
        "click to copy, or drag into any app",
        "щелчок \u{2014} копия, или перетащите",
    ),
    ("{} h ahead of here", "На {} ч больше, чем здесь"),
    ("{} h behind here", "На {} ч меньше, чем здесь"),
    ("Delete tasks: {}?", "Удалить задачи: {}?"),
    ("Delete done tasks: {}?", "Удалить выполненные задачи: {}?"),
    (
        "Delete the list and its tasks: {}?",
        "Удалить список и задачи в нём: {}?",
    ),
    ("Open {}?", "Открыть {}?"),
    ("Only {} more fit", "Поместится ещё только {}"),
    ("Certificate {}", "Сертификат {}"),
    ("{} \u{2022} Certificate {}", "{} \u{2022} Сертификат {}"),
    (
        "{} \u{2022} New hub \u{2014} needs setup",
        "{} \u{2022} Новый сервер \u{2014} нужна настройка",
    ),
    ("Set up {}", "Настройка сервера {}"),
    ("Sign in to {}", "Вход на сервер {}"),
    ("Connected to {}.", "Подключено к серверу {}."),
    (
        "Move {} tasks from this device to the hub?",
        "Перенести задачи с этого устройства на сервер ({})?",
    ),
    (
        "{} wants to join. It shows {}.",
        "{} хочет подключиться. На нём показано {}.",
    ),
    ("A new device \u{2022} {}", "Новое устройство \u{2022} {}"),
    ("Signed in to {} as {}", "Вход на сервер {} выполнен: {}"),
    (
        "Confirm on your other device: it shows {}",
        "Подтвердите на другом устройстве: там показано {}",
    ),
    (
        "{} signed in on {} with a code by e-mail",
        "{} вошёл на устройстве {} с кодом по e-mail",
    ),
    (
        "{} signed in on {} with an invite",
        "{} вошёл на устройстве {} по приглашению",
    ),
    // An Ondaero account.
    (
        "A code is on its way to {}. It works for 10 minutes.",
        "Код отправлен на {}. Он действует 10 минут.",
    ),
    ("A code is on its way to {}", "Код отправлен на {}"),
    (
        "No other device? Request a new recovery code after {}. You can close Ondaero now.",
        "Нет доступа к другим устройствам? После {} запросите новый код для восстановления. Сейчас Ondaero можно закрыть.",
    ),
    (
        "Move {} tasks from this device to your account?",
        "Перенести задачи с этого устройства в аккаунт ({})?",
    ),
    (
        "{} wants to sign in to your account. It shows {}.",
        "{} хочет войти в ваш аккаунт. На нём показано {}.",
    ),
    ("Signed in as {}", "Вход выполнен: {}"),
    (
        "View only \u{2022} made on {} \u{2022} until {}",
        "Чтение \u{2022} создан на «{}» \u{2022} до {}",
    ),
    (
        "View and change \u{2022} made on {} \u{2022} until {}",
        "Чтение и изменение \u{2022} создан на «{}» \u{2022} до {}",
    ),
    (
        "View only \u{2022} made on {}",
        "Чтение \u{2022} создан на «{}»",
    ),
    (
        "View and change \u{2022} made on {}",
        "Чтение и изменение \u{2022} создан на «{}»",
    ),
    ("View only \u{2022} until {}", "Чтение \u{2022} до {}"),
    (
        "View and change \u{2022} until {}",
        "Чтение и изменение \u{2022} до {}",
    ),
    (
        "Can\u{2019}t reach your other devices? In {} h a new code signs this device in without them",
        "Нет доступа к другим устройствам? Через {} ч новый код впустит это устройство без них",
    ),
    (
        "{} signed in to your account without approval. Not you? Remove it below",
        "{} вошло в ваш аккаунт без подтверждения. Не вы? Удалите его ниже",
    ),
    (
        "{} signed in to your account, allowed on one of your devices",
        "{} вошло в ваш аккаунт с разрешения одного из ваших устройств",
    ),
    (
        "{} signed in to your account. Not you? Remove it below",
        "{} вошло в ваш аккаунт. Не вы? Удалите его ниже",
    ),
];

const STARTS: &[(&str, &str)] = &[
    ("Phone \u{2022} ", "Телефон \u{2022} "),
    ("Tablet \u{2022} ", "Планшет \u{2022} "),
    ("Windows \u{2022} ", "Windows \u{2022} "),
    ("Linux \u{2022} ", "Linux \u{2022} "),
    ("Device \u{2022} ", "Устройство \u{2022} "),
    ("Sending to ", "Отправляю на "),
    ("Receiving from ", "Принимаю от "),
    ("Sent to ", "Отправлено на "),
    ("Received from ", "Получено от "),
    ("Not sent to ", "Не отправлено на "),
    ("Not received from ", "Не получено от "),
    ("Updated ", "Обновлено "),
    ("As of ", "На "),
    ("Version ", "Версия "),
    ("Update to Ondaero ", "Обновить Ondaero до "),
    ("Install ", "Установить "),
    ("Uninstall ", "Удалить "),
    ("Update ", "Обновить "),
    ("Find ", "Найти "),
    ("Searching the web for ", "Ищу в интернете: "),
];

const DATE_WORDS: &[(&str, &str)] = &[
    ("Mon", "Пн"),
    ("Tue", "Вт"),
    ("Wed", "Ср"),
    ("Thu", "Чт"),
    ("Fri", "Пт"),
    ("Sat", "Сб"),
    ("Sun", "Вс"),
    ("Monday", "Понедельник"),
    ("Tuesday", "Вторник"),
    ("Wednesday", "Среда"),
    ("Thursday", "Четверг"),
    ("Friday", "Пятница"),
    ("Saturday", "Суббота"),
    ("Sunday", "Воскресенье"),
    ("Jan", "янв"),
    ("Feb", "фев"),
    ("Mar", "мар"),
    ("Apr", "апр"),
    ("May", "мая"),
    ("Jun", "июн"),
    ("Jul", "июл"),
    ("Aug", "авг"),
    ("Sep", "сен"),
    ("Oct", "окт"),
    ("Nov", "ноя"),
    ("Dec", "дек"),
    ("January", "Январь"),
    ("February", "Февраль"),
    ("March", "Март"),
    ("April", "Апрель"),
    ("June", "Июнь"),
    ("July", "Июль"),
    ("August", "Август"),
    ("September", "Сентябрь"),
    ("October", "Октябрь"),
    ("November", "Ноябрь"),
    ("December", "Декабрь"),
    ("JANUARY", "ЯНВАРЬ"),
    ("FEBRUARY", "ФЕВРАЛЬ"),
    ("MARCH", "МАРТ"),
    ("APRIL", "АПРЕЛЬ"),
    ("MAY", "МАЙ"),
    ("JUNE", "ИЮНЬ"),
    ("JULY", "ИЮЛЬ"),
    ("AUGUST", "АВГУСТ"),
    ("SEPTEMBER", "СЕНТЯБРЬ"),
    ("OCTOBER", "ОКТЯБРЬ"),
    ("NOVEMBER", "НОЯБРЬ"),
    ("DECEMBER", "ДЕКАБРЬ"),
    ("Today", "Сегодня"),
    ("AM", "AM"),
    ("PM", "PM"),
];

const LINES: &[(&str, &str)] = &[
    (
        "Use HH:MM in 24-hour time",
        "Введите время как ЧЧ:ММ, например 14:30",
    ),
    (
        "Use YYYY-MM-DD for the date",
        "Введите дату как ГГГГ-ММ-ДД, например 2027-01-15",
    ),
    (
        "The clipboard history couldn\u{2019}t be read; its pictures are kept as they are",
        "Историю буфера обмена не удалось прочитать; её картинки остались на месте",
    ),
    (
        "Turn them on in Ondaero\u{2019}s settings",
        "Включите их в настройках Ondaero",
    ),
    (
        "Can\u{2019}t reach the lyrics",
        "Не удалось загрузить текст песни",
    ),
    (
        "Check your connection \u{b7} trying again soon",
        "Проверьте интернет · скоро попробуем ещё раз",
    ),
    (
        "The list is full: remove one to add another",
        "Список заполнен: удалите что-нибудь, чтобы добавить новое",
    ),
    (
        "Links and files online can\u{2019}t be kept",
        "Ссылки и файлы из интернета здесь не хранятся",
    ),
    (
        "The Shelf\u{2019}s list couldn\u{2019}t be read; its files are kept as they are",
        "Список Полки не удалось прочитать; сами файлы остались на месте",
    ),
    (
        "Open Claude Code to refresh its sign-in",
        "Откройте Claude Code, чтобы обновить вход",
    ),
    (
        "Sign in again with Claude Code",
        "Войдите в Claude Code заново",
    ),
    (
        "Could not reach Claude; showing the last numbers",
        "Claude не отвечает; показаны последние данные",
    ),
    (
        "Reading from Antigravity…",
        "Получаем данные из Antigravity…",
    ),
    (
        "Run agy in a terminal to sign in to Antigravity",
        "Чтобы войти в Antigravity, запустите agy в терминале",
    ),
    (
        "Antigravity didn’t answer; open this page again in a few minutes",
        "Antigravity не ответил; откройте эту страницу ещё раз через несколько минут",
    ),
    (
        "Read from Antigravity when this page opens, at most every 30 minutes",
        "Данные берутся из Antigravity, когда эта страница открыта, не чаще раза в 30 минут",
    ),
    (
        "Ondaero wants to run this \u{b7} asks for your password",
        "Ondaero хочет выполнить это · понадобится ваш пароль",
    ),
    (
        "Could not open Snipping Tool",
        "Не удалось открыть «Ножницы»",
    ),
    (
        "Check that Snipping Tool is installed",
        "Проверьте, что «Ножницы» установлены",
    ),
    (
        "Click the blinking shield on the taskbar",
        "Нажмите на мигающий щит на панели задач",
    ),
    (
        "Windows could not open its screenshot tool",
        "Windows не смогла открыть программу для снимков экрана",
    ),
    ("Windows did not lock", "Windows не заблокировалась"),
    (
        "Windows has no app that opens it",
        "В Windows нет программы, которая это откроет",
    ),
    (
        "Windows kept another window in front; it flashes in the taskbar",
        "Windows оставила впереди другое окно; нужное мигает на панели задач",
    ),
    (
        "Windows asked it, but it stayed as it was",
        "Windows передала просьбу, но окно не изменилось",
    ),
    (
        "Couldn\u{2019}t save to Downloads",
        "Не удалось сохранить в «Загрузки»",
    ),
    (
        "Pins full \u{b7} unpin one",
        "Закреплено максимум · открепите что-нибудь",
    ),
    ("Couldn\u{2019}t copy", "Не удалось скопировать"),
    ("It can\u{2019}t be read", "Не удалось прочитать"),
    (
        "Downloads can\u{2019}t be written to",
        "Нет доступа на запись в «Загрузки»",
    ),
    (
        "Too many files of that name in Downloads",
        "В «Загрузках» слишком много файлов с таким именем",
    ),
    (
        "Not on a network \u{b7} connect to Wi-Fi first",
        "Нет сети · сначала подключитесь к Wi-Fi",
    ),
    (
        "From your phone \u{b7} on the Shelf",
        "С телефона · на Полке",
    ),
    (
        "This computer\u{2019}s network changed",
        "Сеть этого компьютера изменилась",
    ),
    ("Asking to run it\u{2026}", "Просим разрешение на запуск…"),
    (
        "Ondaero couldn\u{2019}t reach GitHub to look for a new version",
        "Не удалось связаться с GitHub, чтобы проверить новую версию",
    ),
    (
        "The settings couldn\u{2019}t all be read; the rest are as Ondaero came, the file kept beside them",
        "Прочитались не все настройки: остальные сброшены, прежний файл сохранён рядом",
    ),
    ("Second screen only", "Только второй экран"),
    ("Views", "Подборки"),
    ("Theme: as in Windows", "Тема: как в Windows"),
    ("Theme: light", "Тема: светлая"),
    ("Theme: dark", "Тема: тёмная"),
    ("h", "ч"),
    ("min", "мин"),
    (
        "From every list you can see",
        "Из всех доступных вам списков",
    ),
    ("Invite", "Пригласить"),
    ("Schedule", "Расписание"),
    ("What needs doing?", "Что нужно сделать?"),
    ("Nothing is assigned to you", "Вам ничего не назначено"),
    (
        "Tasks others give you in shared lists show here.",
        "Здесь появятся задачи, которые вам дадут в общих списках.",
    ),
    ("due then", "срок"),
    ("Nothing that day.", "На этот день ничего нет."),
    ("Nothing at a set time.", "Ничего на определённое время."),
    ("Not set", "Не указано"),
    ("Not pinned", "Не закреплена"),
    ("On unlock", "При входе"),
    ("of", "из"),
    ("Show the lists", "Показать списки"),
    ("Hide the lists", "Скрыть списки"),
    ("Whole window", "На всё окно"),
    ("Smaller", "Уменьшить"),
    (
        "Allow or deny, and when it is done \u{b7} in Codex, type /hooks once and allow Ondaero",
        "Разрешить или запретить, и когда готово \u{b7} один раз введите /hooks в Codex и разрешите Ondaero",
    ),
    (
        "In Codex, type /hooks once and allow Ondaero",
        "Один раз введите /hooks в Codex и разрешите Ondaero",
    ),
    (
        "Install Node.js, then in a terminal: npm i -g @openai/codex. Then run codex login",
        "Установите Node.js, затем в терминале: npm i -g @openai/codex. Потом запустите codex login",
    ),
    ("resets soon", "скоро сброс"),
    ("View", "Вид"),
    ("PC only", "Только для ПК"),
    ("Phone only", "Только для телефона"),
    ("5 hours", "5 часов"),
    ("Check time", "Проверьте время"),
    ("Sign in to Ondaero", "Войти в Ondaero"),
    ("Bin", "Корзина"),
    ("Put back", "Вернуть"),
    ("Change history", "История изменений"),
    ("Automations", "Автоматизации"),
    ("Automations\u{2026}", "Автоматизации\u{2026}"),
    (
        "Write or change on the site",
        "Создать или изменить на сайте",
    ),
    ("Turn off here", "Выключить здесь"),
    ("Turn on here", "Включить здесь"),
    ("Allow and turn on", "Разрешить и включить"),
    ("Leave it off", "Оставить выключенной"),
    ("Tasks for today: {count}", "Задач на сегодня: {count}"),
    (
        "Left for today or late: {count}",
        "Осталось на сегодня и просрочено: {count}",
    ),
    (
        "Tell me every workday at 18:00 how many tasks are left for today",
        "По будням в 18:00 сообщать мне, сколько задач осталось",
    ),
    (
        "Tell me when a task is late",
        "Сообщать мне, когда задача просрочена",
    ),
    (
        "Tell me when somebody finishes a task",
        "Сообщать мне, когда кто-то выполнил задачу",
    ),
    (
        "Tell me every workday at 9:00 how many tasks are for today",
        "По будням в 9:00 сообщать мне, сколько задач на сегодня",
    ),
    ("All my tasks", "Все мои задачи"),
    ("its place is gone", "её места больше нет"),
    (
        "Ondaero does this for you when something happens. They are only yours: others do not see them.",
        "Ondaero делает это за вас, когда что-то случается. Они только ваши: другие их не видят.",
    ),
    ("These work here too", "Здесь тоже работают"),
    ("On boards and tasks", "На досках и в задачах"),
    (
        "There are none here yet. Start with a ready one:",
        "Здесь пока нет автоматизаций. Начните с готовой:",
    ),
    (
        "None for this place alone. A ready one:",
        "Отдельных для этого места нет. Готовая:",
    ),
    (
        "Its place is gone: it does nothing",
        "Её места больше нет: она ничего не делает",
    ),
    ("Set for: {name}", "Задана для: {name}"),
    (
        "Turned off in: {name}",
        "Здесь не работает. Выключена в: {name}",
    ),
    ("Stopped: {why}", "Остановлена: {why}"),
    ("Off: your yes is needed", "Выключена: нужно ваше согласие"),
    ("Last worked {when}", "Последний раз сработала {when}"),
    (
        "Did not work out {when}: {why}",
        "Не получилось {when}: {why}",
    ),
    (
        "Last had nothing to do, {when}: {why}",
        "Последний раз ничего не сделала, {when}: {why}",
    ),
    ("Waiting its turn", "Ждёт очереди"),
    ("Has not worked yet", "Ещё не срабатывала"),
    (
        "Others will see this. In \u{201C}{name}\u{201D} it will, each time and without asking you:",
        "Это увидят другие. Каждый раз, не спрашивая вас, в «{name}» она будет:",
    ),
    (
        "It acts in your name and with your rights. You can turn it off at any time.",
        "Она действует от вашего имени и с вашими правами. Выключить можно в любой момент.",
    ),
    (
        "The hub could not be reached: nothing was changed.",
        "Сервер недоступен: ничего не изменено.",
    ),
    (
        "It was changed on another device meanwhile: look at it again.",
        "Её тем временем изменили на другом устройстве: посмотрите ещё раз.",
    ),
    (
        "Nothing was changed. Try again.",
        "Ничего не изменено. Попробуйте ещё раз.",
    ),
    ("a column that is gone", "колонка, которой больше нет"),
    ("somebody who left", "тот, кто вышел"),
    ("when a task is late", "когда задача просрочена"),
    ("before a task is due", "перед сроком задачи"),
    ("when a task is completed", "когда задача выполнена"),
    ("when a task moves", "когда задачу переместили"),
    (
        "when a task is given to somebody",
        "когда задачу кому-то поручили",
    ),
    ("when a new task appears", "когда появилась новая задача"),
    ("when somebody comments", "когда кто-то написал комментарий"),
    ("when the priority changes", "когда сменился приоритет"),
    (
        "when the hot mark changes",
        "когда задача стала горящей или перестала",
    ),
    (
        "when an AI assistant finishes",
        "когда ИИ-ассистент закончил",
    ),
    (
        "before an event in the calendar",
        "перед событием календаря",
    ),
    ("when it starts", "в момент начала"),
    ("task name", "название задачи"),
    ("board", "доска"),
    ("due date", "срок"),
    ("tasks for today", "задач на сегодня"),
    ("event name", "название события"),
    ("start time", "время начала"),
    ("place", "место"),
    (
        "Tell me 10 minutes before an event in my calendar",
        "За 10 минут до события календаря сообщать мне",
    ),
    ("at {at}, {days}", "в {at}, {days}"),
    (
        "when something newer than this program happens",
        "когда случилось то, чего эта версия программы не знает",
    ),
    ("on weekdays", "по будням"),
    ("every day", "каждый день"),
    ("when it is due", "в сам срок"),
    ("only if {all}", "только если {all}"),
    (" or ", " или "),
    ("it is hot", "горящая"),
    ("it is not hot", "не горящая"),
    ("priority", "приоритет"),
    ("status", "статус"),
    ("assigned to", "на ком"),
    ("nobody", "ни на ком"),
    ("whoever it is on", "на ком задача"),
    ("yourself", "мне"),
    ("whoever made it", "кто её создал"),
    ("notify {people}", "отправить уведомление: {people}"),
    (
        "set priority \u{201C}{value}\u{201D}",
        "поставить приоритет «{value}»",
    ),
    ("mark as hot", "отметить горящей"),
    ("take off the hot mark", "снять отметку «Горящая»"),
    ("move to \u{201C}{value}\u{201D}", "переместить в «{value}»"),
    (
        "make the task \u{201C}{title}\u{201D}",
        "создать задачу «{title}»",
    ),
    (
        "do something newer than this program",
        "сделать то, чего эта версия программы не знает",
    ),
    ("the conditions did not fit", "условия не подошли"),
    (
        "the task, its date or the event changed meanwhile",
        "задача, её срок или событие тем временем изменились",
    ),
    (
        "the task or its place is gone",
        "задачи или её места больше нет",
    ),
    ("it was turned off", "она была выключена"),
    (
        "automations set each other off in a circle",
        "автоматизации запускали друг друга по кругу",
    ),
    (
        "you may not change this any more",
        "вам больше нельзя это менять",
    ),
    ("there is no such column there", "там нет такой колонки"),
    (
        "the task did not take this change",
        "задача не приняла это изменение",
    ),
    (
        "the server could not do it then",
        "сервер тогда не смог это сделать",
    ),
    (
        "others see this place now, so your yes is needed again",
        "это место теперь видят другие, нужно снова ваше согласие",
    ),
    (
        "it worked too often in one hour",
        "слишком часто срабатывала за один час",
    ),
    (
        "too many automations worked that day",
        "за день сработало слишком много автоматизаций",
    ),
    (
        "it failed several times in a row",
        "несколько раз подряд не получилось",
    ),
    ("Put back as it was", "Вернуть как было"),
    ("The bin is empty", "Корзина пуста"),
    (
        "Deleted tasks stay here for {days} days and then are gone for good. Tasks of a deleted list do not come here.",
        "Удалённые задачи лежат здесь {days} дней, потом исчезают насовсем. Задачи удалённого списка сюда не попадают.",
    ),
    (
        "The task has not been changed in the last {days} days.",
        "За последние {days} дней задачу не меняли.",
    ),
    (
        "What the task said before each change. Kept for {days} days.",
        "Что было в задаче до каждого изменения. Хранится {days} дней.",
    ),
    ("The task says the same now", "Сейчас в задаче то же самое"),
    ("through {name}", "через {name}"),
    ("State", "Состояние"),
    ("It was done", "Выполнена"),
    ("It was not done", "Не выполнена"),
    ("not here any more", "нет в списке"),
    ("deleted account", "удалённый аккаунт"),
    (
        "No connection to the hub. They show here once it is back.",
        "Нет связи с сервером. Всё появится здесь само, как только она вернётся.",
    ),
    ("The hub could not be reached.", "Нет связи с сервером."),
    (
        "The hub could not be reached: nothing was put back.",
        "Нет связи с сервером: ничего не возвращено.",
    ),
    (
        "You may only look here: nothing was put back.",
        "Здесь можно только смотреть: ничего не возвращено.",
    ),
    (
        "It is gone for good or no longer open to you.",
        "Она удалена насовсем или вам больше не видна.",
    ),
    (
        "The task changed meanwhile: look at it again and put it back.",
        "Задачу тем временем изменили: посмотрите ещё раз и верните.",
    ),
    (
        "Nothing was put back. Try again.",
        "Ничего не возвращено. Попробуйте ещё раз.",
    ),
    (
        "Sign in to create shared spaces and invite people.",
        "Войдите, чтобы создавать общие пространства и приглашать людей.",
    ),
    ("Your day is clear", "На сегодня дел нет"),
    (
        "Only this board. The person must already have an account on this hub.",
        "Доступ только к этой доске. У человека уже должен быть аккаунт на этом сервере.",
    ),
    ("Also due today:", "Срок сегодня, но не в «Моём дне»:"),
    ("Overdue tasks:", "Просрочено:"),
    ("Delete the list", "Удалить список"),
    ("Tasks deleted with it:", "Вместе с ним удалится задач:"),
    (
        "Completed tasks that will be deleted:",
        "Будет удалено выполненных задач:",
    ),
    (
        "Choose a person above to send the invitation",
        "Выберите человека, чтобы отправить приглашение",
    ),
    (
        "Type an email address to send the invitation",
        "Впишите почту, чтобы отправить приглашение",
    ),
    (
        "Type an email address or choose a person to send the invitation",
        "Впишите почту или выберите человека, чтобы отправить приглашение",
    ),
    ("Checked today", "Проверено сегодня"),
    ("Checked yesterday", "Проверено вчера"),
    (
        "Checked today; Ondaero isn’t looking on its own",
        "Проверено сегодня; сама Ondaero не проверяет",
    ),
    (
        "Checked yesterday; Ondaero isn’t looking on its own",
        "Проверено вчера; сама Ondaero не проверяет",
    ),
    (
        "GitHub limits how often it is asked from one network, and this one reached it. Try again now",
        "GitHub ограничивает частоту запросов из одной сети. Сейчас можно попробовать снова",
    ),
    (
        "GitHub limits how often it is asked from one network, and this one reached it. Try again in a minute",
        "GitHub ограничивает частоту запросов из одной сети. Попробуйте через минуту",
    ),
    (
        "GitHub limits how often it is asked from one network, and this one reached it. Try again in an hour",
        "GitHub ограничивает частоту запросов из одной сети. Попробуйте через час",
    ),
    ("Invitation for:", "Приглашение для:"),
    ("Previous month", "Предыдущий месяц"),
    ("Next month", "Следующий месяц"),
    ("Earlier", "Раньше"),
    ("Later", "Позже"),
    ("Workspaces", "Пространства"),
    (
        "Ondaero couldn’t reach GitHub. Check the internet connection, then try again",
        "Нет связи с GitHub. Проверьте интернет и попробуйте ещё раз",
    ),
    (
        "That version isn’t all on GitHub yet. Try again in a while",
        "Новая версия ещё не полностью выложена. Попробуйте позже",
    ),
    (
        "The download didn’t come through whole. Try again",
        "Файл скачался не полностью. Попробуйте ещё раз",
    ),
    (
        "The download isn’t signed by Ondaero’s publisher. Nothing was installed",
        "Скачанный файл не подписан издателем Ondaero. Ничего не установлено",
    ),
    (
        "Ondaero couldn’t save the download. Free some space, then try again",
        "Не удалось сохранить файл. Освободите место на диске и попробуйте ещё раз",
    ),
    (
        "The setup stopped before it finished. Nothing was changed; try again",
        "Установка прервалась. Ничего не изменилось, попробуйте ещё раз",
    ),
    ("Looking for a new version…", "Ищу новую версию…"),
    (
        "Couldn’t look for a new version",
        "Не удалось проверить обновления",
    ),
    (
        "Ondaero isn’t looking for new versions on its own",
        "Ondaero не проверяет обновления сама",
    ),
    ("You’re up to date", "У вас последняя версия"),
    ("No events · add one above", "Событий нет · добавьте сверху"),
    (
        "Windows’ calendars need a signed Ondaero",
        "Календари Windows доступны только подписанной версии Ondaero",
    ),
    (
        "Windows’ calendars are not available here",
        "Календари Windows здесь недоступны",
    ),
    (
        "Pick cards for Home in Settings → Pages → Home",
        "Выберите карточки в «Настройки → Страницы → Главная»",
    ),
    (
        "Ondaero would read Windows’ own notification list on this PC. Nothing leaves it.",
        "Ondaero будет читать список уведомлений Windows на этом компьютере. Наружу ничего не уходит.",
    ),
    ("You’re all caught up", "Новых уведомлений нет"),
    (
        "Ondaero can’t read Windows’ notification list here",
        "Не удаётся прочитать список уведомлений Windows",
    ),
    (
        "This Windows keeps it in a way Ondaero doesn’t know yet",
        "Эта версия Windows хранит его в незнакомом виде",
    ),
    (
        "Ondaero reads it again as soon as it changes",
        "Ondaero прочитает его снова, как только он изменится",
    ),
    (
        "Windows didn’t let Ondaero read notifications",
        "Windows не дала Ondaero читать уведомления",
    ),
    (
        "This version of Windows doesn’t share them with apps",
        "Эта версия Windows не показывает их программам",
    ),
    (
        "Ondaero can’t read your notifications",
        "Ondaero не может читать ваши уведомления",
    ),
    (
        "Ondaero can’t read your notifications yet",
        "Ondaero пока не может читать ваши уведомления",
    ),
    (
        "Allow it in Windows’ privacy settings",
        "Разрешите это в настройках приватности Windows",
    ),
    (
        "Windows’ Do not disturb is on • Open its settings",
        "В Windows включён режим «Не беспокоить» • Открыть настройки",
    ),
    (
        "No reminders · add one with +",
        "Задач нет · добавьте кнопкой +",
    ),
    (
        "Turn it on in Settings → Pages → Clipboard",
        "Включите в «Настройки → Страницы → Буфер обмена»",
    ),
    (
        "Allow it here with the code it shows",
        "Разрешите здесь по коду с его экрана",
    ),
    (
        "This network looks public · use your phone’s hotspot",
        "Похоже, сеть общественная · раздайте интернет с телефона",
    ),
    (
        "Open Wi-Fi: others nearby could see the files · try a hotspot",
        "Wi-Fi без пароля: файлы могут увидеть рядом · раздайте интернет с телефона",
    ),
    (
        "Phone can’t connect? Let Ondaero through Windows Firewall",
        "Телефон не подключается? Разрешите Ondaero в брандмауэре Windows",
    ),
    (
        "Can’t scan? Send the link another way",
        "Не сканируется? Отправьте ссылку иначе",
    ),
    (
        "Update from Ondaero's icon in the notification area, or in Settings.",
        "Обновите через значок Ondaero возле часов или в настройках.",
    ),
    (
        "Try again from Ondaero’s icon in a moment",
        "Попробуйте ещё раз через значок Ondaero возле часов",
    ),
    (
        "Nothing picked for today yet",
        "На сегодня пока ничего не выбрано",
    ),
    (
        "You can look at this list but not change it. Ask its owner for the right to edit.",
        "Этот список можно только смотреть. Чтобы менять задачи, попросите у владельца право на изменения.",
    ),
    (
        "This list is view only: its tasks can't be ticked or changed. Ask its owner for the right to edit.",
        "Список только для просмотра: отмечать и менять задачи нельзя. Попросите у владельца право на изменения.",
    ),
    ("Type a time like 9:30", "Введите время, например 9:30"),
    (
        "No connection to the hub. Changes are sent once it is back.",
        "Нет связи с сервером. Изменения уйдут, когда она вернётся.",
    ),
    (
        "No connection to the hub yet. Your tasks show here once it is there.",
        "Связи с сервером пока нет. Задачи появятся, когда она будет.",
    ),
    ("Delete list", "Удалить список"),
    (
        "Everyone in this workspace loses this list. It can't be brought back.",
        "Список исчезнет у всех участников пространства. Вернуть его нельзя.",
    ),
    ("The list can't be brought back.", "Вернуть список нельзя."),
    ("Clear completed tasks?", "Удалить выполненные задачи?"),
    ("Clear completed…", "Удалить выполненные…"),
    (
        "They are deleted for everyone who sees them. You can undo it for a few seconds.",
        "Они удалятся у всех, кто их видит. Сразу после удаления можно нажать «Отменить».",
    ),
    (
        "Can add, change and complete tasks",
        "Сможет добавлять, менять и выполнять задачи",
    ),
    (
        "Can only look, not change anything",
        "Сможет только смотреть, без изменений",
    ),
    ("Page settings", "Настройки страницы"),
    ("Expand the menu", "Развернуть меню"),
    // The Tasks window.
    ("Ondaero Tasks", "Задачи Ondaero"),
    ("Tasks\u{2026}", "Задачи\u{2026}"),
    ("Tasks", "Задачи"),
    ("Demo", "Демо"),
    ("My day", "Мой день"),
    ("Assigned to me", "Назначено мне"),
    ("Account", "Аккаунт"),
    ("Next 7 days", "Следующие 7 дней"),
    ("All tasks", "Все задачи"),
    ("Create view", "Новая подборка"),
    ("My lists", "Мои списки"),
    (
        "Private My day is not available for this workspace yet",
        "Личный план на день пока недоступен для этого пространства",
    ),
    ("Main list", "Основной список"),
    ("Join by code", "Войти по коду из письма"),
    ("Invitation code", "Код из письма"),
    ("Spaces", "Пространства"),
    ("Workspace unavailable", "Пространство недоступно"),
    (
        "Members have access to every list and board in this workspace.",
        "Участники получат доступ ко всем спискам и доскам этого пространства.",
    ),
    (
        "No contacts from other spaces. Email invitations are disabled on this hub.",
        "В других пространствах пока нет контактов. Приглашения по почте на этом сервере отключены.",
    ),
    ("Members", "Участники"),
    ("No answer yet", "Ещё нет ответа"),
    ("Close access", "Закрыть доступ"),
    ("you", "вы"),
    ("Invited to the board", "Приглашение на доску"),
    (
        "Invited to the whole workspace",
        "Приглашение во всё пространство",
    ),
    (
        "No answer yet. The invitation lasts until {day}.",
        "Ответа пока нет. Приглашение действует до {day}.",
    ),
    (
        "Taken back, the link and the code in the email no longer work.",
        "Если отозвать, ссылка и код из письма больше не сработают.",
    ),
    ("Take back the invitation", "Отозвать приглашение"),
    (
        "The invitation for {email} is taken back.",
        "Приглашение для {email} отозвано.",
    ),
    ("No longer a member here", "Этого человека здесь уже нет"),
    ("What they may do here", "Что здесь можно этому человеку"),
    (
        "A change works at once on all of their devices.",
        "Изменение сразу действует на всех устройствах человека.",
    ),
    ("Remove from the board", "Убрать с доски"),
    ("Remove from the workspace", "Убрать из пространства"),
    (
        "{name} loses this board at once. Tasks stay, but are no longer assigned to them. Only a new invitation \
         brings them back.",
        "{name}: доступ к этой доске пропадёт сразу. Задачи останутся, но без этого исполнителя. Вернуть можно \
         только новым приглашением.",
    ),
    (
        "{name} loses every list of this workspace at once. Their own tasks and other workspaces are not touched. \
         Only a new invitation brings them back.",
        "{name}: доступ ко всем спискам этого пространства пропадёт сразу. Личные задачи и другие пространства \
         человека не затронуты. Вернуть можно только новым приглашением.",
    ),
    (
        "Unfinished tasks here: {count}. Who takes them over?",
        "Незавершённых задач здесь: {count}. Кому передать?",
    ),
    (
        "Nobody: they stay unassigned",
        "Никому, оставить без исполнителя",
    ),
    (
        "{name}: now \u{201C}{role}\u{201D}.",
        "{name}: теперь «{role}».",
    ),
    ("{name} is no longer here.", "Доступ закрыт: {name}."),
    (
        "Tasks handed to {to}: {count}.",
        "Задачи переданы: {to} ({count}).",
    ),
    (
        "Nothing has changed: the hub refused. Try again.",
        "Ничего не изменилось: сервер отказал. Попробуйте ещё раз.",
    ),
    (
        "You may only look here. To change tasks, ask the owner to let you edit.",
        "Вы можете только смотреть. Чтобы менять задачи, попросите у владельца права на изменение.",
    ),
    (
        "You may change lists and tasks. The owner invites people and sets what they may do.",
        "Вы можете менять списки и задачи. Приглашает людей и меняет права владелец.",
    ),
    ("Owner", "Владелец"),
    ("Can edit", "Может менять"),
    ("View only", "Только просмотр"),
    ("Access · Can edit", "Права · Редактор"),
    ("Access · View only", "Права · Чтение"),
    ("Add people", "Добавить людей"),
    ("Send invitation", "Отправить приглашение"),
    ("Sending invitation…", "Отправка приглашения…"),
    ("Invitation sent.", "Приглашение отправлено."),
    (
        "The hub did not confirm the invitation.",
        "Сервер не подтвердил приглашение.",
    ),
    ("From other spaces", "Из других пространств"),
    ("Connect a hub", "Подключить сервер"),
    (
        "Connect a hub to create spaces and invite people.",
        "Подключите сервер, чтобы создавать пространства и приглашать людей.",
    ),
    (
        "This hub does not support shared spaces.",
        "Этот сервер не поддерживает общие пространства.",
    ),
    ("Invite by email", "Пригласить по email"),
    ("Email address", "Адрес почты"),
    (
        "Email invites are not available on this hub",
        "Этот сервер пока не поддерживает приглашения по email",
    ),
    (
        "Enter your teammate's email address",
        "Введите email коллеги",
    ),
    (
        "Email invitation code, then Enter",
        "Код из письма, затем Enter",
    ),
    ("Accept email invitation", "Принять приглашение из письма"),
    ("Enter the code from your email", "Введите код из письма"),
    (
        "Email invitation queued for delivery.",
        "Приглашение поставлено в очередь на отправку.",
    ),
    (
        "Email invitation accepted.",
        "Приглашение из письма принято.",
    ),
    (
        "The hub did not confirm the email invitation.",
        "Сервер не подтвердил приглашение по email.",
    ),
    (
        "The email invitation could not be queued.",
        "Не удалось поставить письмо в очередь.",
    ),
    (
        "This invitation code could not be accepted.",
        "Не удалось принять приглашение по этому коду.",
    ),
    ("Self-hosted mail", "Почта своего сервера"),
    ("Email invitations", "Приглашения по email"),
    ("SMTP is enabled on the hub", "SMTP настроен на сервере"),
    (
        "Set up SMTP on the hub server. Never enter SMTP credentials here.",
        "Настройте SMTP на самом сервере. Не вводите пароль SMTP здесь.",
    ),
    (
        "Waiting for the hub to queue the invitation…",
        "Ждём подтверждения сервера…",
    ),
    (
        "Checking the invitation code…",
        "Проверяем код приглашения…",
    ),
    (
        "Too many invitations. Try again later.",
        "Слишком много приглашений. Попробуйте позже.",
    ),
    ("Hub chat", "Чат на сервере"),
    ("Hub assistant", "Ассистент сервера"),
    ("Write to Hub chat", "Сообщение в чат сервера"),
    ("Copy answer", "Копировать ответ"),
    ("Waiting for the hub…", "Ждём ответа сервера…"),
    (
        "No reply from the hub. Reopen chat to check history before sending again.",
        "Сервер не ответил. Откройте чат снова и проверьте историю перед повтором.",
    ),
    (
        "Only the text you type is sent to Hub chat. Local files are not attached.",
        "В чат сервера отправляется только введённый текст. Локальные файлы не прикрепляются.",
    ),
    (
        "Hub chat is unavailable on this hub",
        "Чат на этом сервере недоступен",
    ),
    (
        "Hub chat is limited to devices with hub owner access.",
        "Чат сервера доступен только устройствам владельца.",
    ),
    (
        "Hub chat is busy. Try again later.",
        "Чат сервера занят. Попробуйте позже.",
    ),
    (
        "Hub chat messages are limited to 4,000 bytes.",
        "Сообщение не должно превышать 4000 байт.",
    ),
    (
        "The hub could not reach the chat provider.",
        "Сервер не смог связаться с провайдером чата.",
    ),
    (
        "The hub did not accept this chat request.",
        "Сервер не принял запрос чата.",
    ),
    (
        "The hub did not return chat history.",
        "Сервер не вернул историю чата.",
    ),
    (
        "Connection lost. Check Hub chat before sending again.",
        "Связь потеряна. Проверьте историю чата перед повтором.",
    ),
    ("Connect to your Hub", "Подключиться к своему серверу"),
    (
        "Get the code from a device already paired with this Hub",
        "Возьмите код на устройстве, которое уже подключено к этому серверу",
    ),
    ("Self-hosted Hub address", "Адрес своего сервера"),
    ("Continue without a Hub", "Продолжить без сервера"),
    ("Continue", "Продолжить"),
    (
        "Host or host:port. Blank: search this network",
        "Имя или имя:порт. Пусто: поиск в этой сети",
    ),
    (
        "Enter the hub\u{2019}s host or host:port",
        "Введите имя сервера или имя:порт",
    ),
    (
        "Forget the old hub configuration",
        "Забыть прежние настройки сервера",
    ),
    (
        "Needed before joining a hub again",
        "Нужно перед новым подключением к серверу",
    ),
    ("Forget\u{2026}", "Забыть\u{2026}"),
    ("Forget", "Забыть"),
    (
        "Forget the old hub configuration?",
        "Забыть прежние настройки сервера?",
    ),
    (
        "Its address and token here are deleted",
        "Адрес и токен на этом компьютере будут удалены",
    ),
    ("Hub", "Сервер"),
    ("Not connected to a Hub", "Сервер не подключён"),
    (
        "Local tools only. Connect to sync your devices",
        "Только локальные функции. Подключите сервер для синхронизации",
    ),
    ("Connect", "Подключить"),
    ("You", "Вы"),
    ("Send", "Отправить"),
    (
        "No reply from the hub. Try again later.",
        "Сервер не ответил. Попробуйте позже.",
    ),
    (
        "No reply from the hub. Check the invitation before sending it again.",
        "Сервер не ответил. Проверьте приглашение перед повторной отправкой.",
    ),
    (
        "No reply from the hub. Check your workspaces before trying again.",
        "Сервер не ответил. Перед повтором проверьте список пространств.",
    ),
    (
        "Local tools remain available. Hub synchronization is off.",
        "Локальные инструменты доступны. Синхронизация с сервером выключена.",
    ),
    (
        "This computer already has a hub configuration; it was not changed",
        "На этом компьютере уже настроен сервер. Настройки не изменены.",
    ),
    ("Manage workspace", "Управление пространством"),
    ("Delete workspace", "Удалить пространство"),
    (
        "Everyone loses the lists, tasks, comments and files. This cannot be undone.",
        "У всех участников исчезнут списки, задачи, комментарии и файлы. Отменить нельзя.",
    ),
    (
        "I understand, delete it for everyone",
        "Понимаю, удалить у всех",
    ),
    ("Tick the box above first", "Сначала поставьте галочку выше"),
    ("Workspace deleted", "Пространство удалено"),
    ("Workspace renamed", "Пространство переименовано"),
    (
        "Deletion failed. Check the workspace and try again.",
        "Удаление не выполнено. Проверьте пространство и повторите.",
    ),
    ("Try again later", "Повторите позже"),
    ("Lists", "Списки"),
    ("Workspace name", "Название пространства"),
    ("List name", "Название списка"),
    ("New workspace", "Новое пространство"),
    ("Creating workspace…", "Создание пространства…"),
    ("Workspace created", "Пространство создано"),
    ("Workspace invitations", "Приглашения в пространства"),
    (
        "Update the hub to invite people to this board.",
        "Обновите сервер, чтобы приглашать на эту доску.",
    ),
    (
        "If the account exists, the invitation appears in the app.",
        "Если аккаунт существует, приглашение появится в приложении.",
    ),
    ("Incoming invitations", "Входящие приглашения"),
    (
        "Connect to your hub first",
        "Сначала подключитесь к серверу",
    ),
    (
        "The hub did not create the workspace.",
        "Сервер не создал пространство.",
    ),
    (
        "Connection lost. Check your workspaces before trying again.",
        "Связь потеряна. Перед повтором проверьте список пространств.",
    ),
    (
        "This list cannot be added to this workspace",
        "Не удалось добавить список в это пространство",
    ),
    (
        "An invitation cannot be sent right now",
        "Сейчас нельзя отправить приглашение",
    ),
    (
        "The hub did not accept this workspace action.",
        "Сервер отклонил действие с пространством.",
    ),
    (
        "No pending workspace invitations.",
        "Нет ожидающих приглашений.",
    ),
    (
        "{name} invites you to \u{201C}{place}\u{201D}",
        "{name} приглашает вас в \u{ab}{place}\u{bb}",
    ),
    (
        "{name} invites you to the board \u{201C}{place}\u{201D}",
        "{name} приглашает вас на доску \u{ab}{place}\u{bb}",
    ),
    (
        "You are invited to \u{201C}{place}\u{201D}",
        "Вас приглашают в \u{ab}{place}\u{bb}",
    ),
    (
        "You are invited to the board \u{201C}{place}\u{201D}",
        "Вас приглашают на доску \u{ab}{place}\u{bb}",
    ),
    ("Acceptance criteria", "Критерии приёмки"),
    ("Add a comment", "Добавить комментарий"),
    ("Approve", "Подтвердить"),
    ("Approved: it is done", "Подтверждено и выполнено"),
    ("Assignee", "Исполнитель"),
    ("Assignees", "Исполнители"),
    (
        "Assistants wait for your decision: {count}",
        "Ассистенты ждут вашего решения: {count}",
    ),
    ("At the same time: {names}", "В это же время: {names}"),
    ("Change My day", "Изменить «Мой день»"),
    ("Change a board", "Изменить доску"),
    ("Change a status", "Изменить статус"),
    ("Change events", "Изменить события"),
    ("Change my plan", "Изменить мой план"),
    ("Change something else", "Другое изменение"),
    ("Change tasks", "Изменить задачи"),
    ("Change work details", "Изменить сведения о работе"),
    ("Columns", "Колонки"),
    ("Complete a task", "Завершить задачу"),
    ("Decided", "Решённые"),
    ("Delete a task", "Удалить задачу"),
    ("Delete events", "Удалить события"),
    ("Due date", "Дата"),
    ("Holds it, minutes", "На сколько минут"),
    ("It was not done.", "Не выполнено."),
    ("Kind", "Вид"),
    ("New board", "Новая доска"),
    ("New boards", "Новые доски"),
    ("New events", "Новые события"),
    ("New space", "Новое пространство"),
    ("New tasks", "Новые задачи"),
    (
        "Nothing yet. Open a task and press \u{201C}Start working\u{201D}.",
        "Пока пусто. Откройте задачу и нажмите \u{ab}Начать работу\u{bb}.",
    ),
    ("My time", "Моё время"),
    ("My routine", "Мой распорядок"),
    ("Skip", "Пропустить"),
    ("My routine:", "Мой распорядок:"),
    ("In 10 minutes", "Через 10 минут"),
    ("Your day is on", "Ваш день идёт"),
    ("A short sleep", "Короткий сон"),
    (
        "The phone asks whether you are up",
        "Телефон спрашивает, проснулись ли вы",
    ),
    (
        "The phone asks whether your day is over",
        "Телефон спрашивает, закончился ли ваш день",
    ),
    ("You are resting", "Вы отдыхаете"),
    ("{done} of {total} done", "Выполнено {done} из {total}"),
    ("Sent to the phone", "Передано на телефон"),
    (
        "Sent to the phone. It changes here once the phone has taken it in.",
        "Передано на телефон. Здесь изменится, как только телефон это примет.",
    ),
    (
        "No connection to the hub: mark it on the phone for now.",
        "Нет связи с сервером: пока отметьте на телефоне.",
    ),
    (
        "Nothing is ahead. What you do every day is added on the phone.",
        "Впереди ничего нет. Ежедневные дела добавляются на телефоне.",
    ),
    (
        "Only you see it. Your phone keeps the routine: change it there, in Settings, \u{201C}My routine\u{201D}.",
        "Видите только вы. Распорядок хранится в телефоне: изменить его можно там, в настройках, «Мой распорядок».",
    ),
    (
        "What you do every day, one step after another. Your phone keeps it and reminds you; here you see the next step and mark it done.",
        "То, что вы делаете каждый день, шаг за шагом. Телефон хранит распорядок и напоминает, а здесь видно следующий шаг и его можно отметить.",
    ),
    (
        "To see it on this computer",
        "Чтобы видеть его на этом компьютере",
    ),
    (
        "On your phone open Ondaero, then Settings, then \u{201C}My routine\u{201D}.",
        "На телефоне откройте Ondaero, затем «Настройки» и «Мой распорядок».",
    ),
    (
        "Turn it on and add what you do every day: breakfast, lunch, a walk.",
        "Включите его и добавьте то, что делаете каждый день: завтрак, обед, прогулку.",
    ),
    (
        "Lower on that page, under \u{201C}Personal devices\u{201D}, choose this computer.",
        "Ниже на той же странице, в разделе «Личные устройства», выберите этот компьютер.",
    ),
    (
        "Only you see it: not your team, and not assistants.",
        "Видите только вы: ни команда, ни помощники его не видят.",
    ),
    ("Start working", "Начать работу"),
    ("Stop working", "Закончить"),
    ("{hours} h {minutes} min", "{hours} ч {minutes} мин"),
    ("{minutes} min", "{minutes} мин"),
    (
        "a task you no longer see",
        "задача, которую вы больше не видите",
    ),
    (
        "This task is no longer open to you",
        "Эта задача вам больше не открыта",
    ),
    (
        "Write hours:minutes, such as 1:30, and no more than the timer ran",
        "Напишите часы:минуты, например 1:30, и не больше, чем шёл таймер",
    ),
    (
        "The timer has run for {time} without a pause",
        "Таймер шёл {time} без паузы",
    ),
    (
        "How long did you really work? Hours:minutes, such as 1:30",
        "Сколько вы работали на самом деле? Часы:минуты, например 1:30",
    ),
    ("Delete this time", "Удалить это время"),
    (
        "You are working on it now: {time}",
        "Вы сейчас над ней работаете: {time}",
    ),
    ("Paused: {time}", "На паузе: {time}"),
    ("{time} in the last 7 days", "{time} за последние 7 дней"),
    (
        "The time of \u{201C}{title}\u{201D} stops then.",
        "Время задачи \u{ab}{title}\u{bb} при этом остановится.",
    ),
    ("Only you see this time.", "Это время видите только вы."),
    ("Working on:", "Сейчас в работе:"),
    ("Paused:", "На паузе:"),
    ("Worked today: {time}", "Сегодня в работе: {time}"),
    ("Delete {time}?", "Удалить {time}?"),
    ("going on", "идёт сейчас"),
    (
        "The hub could not be reached: your time is as it was.",
        "Сервер не ответил: ваше время не изменилось.",
    ),
    (
        "It was stopped already, or the task is no longer open to you.",
        "Таймер уже остановлен, или эта задача вам больше не открыта.",
    ),
    (
        "Your time did not change. Try again.",
        "Ваше время не изменилось. Попробуйте ещё раз.",
    ),
    (
        "Nothing is waiting for you.",
        "Ничего не ждёт вашего решения.",
    ),
    ("Outcome", "Результат"),
    ("People", "Участники"),
    ("Reason", "Причина"),
    ("Reject", "Отклонить"),
    (
        "Rejected: nothing was changed",
        "Отклонено, ничего не изменилось",
    ),
    ("Release a task", "Освободить задачу"),
    ("Reopen a task", "Вернуть задачу в работу"),
    ("Requests from assistants", "Просьбы ассистентов"),
    ("Role", "Роль"),
    ("Set a reminder", "Поставить напоминание"),
    ("Status", "Статус"),
    ("Summary", "Итог"),
    ("Take a task", "Взять задачу"),
    (
        "The hub could not be reached. Requests are shown again once it can be.",
        "Нет связи с хабом. Просьбы появятся снова, когда она вернётся.",
    ),
    (
        "This request was answered already, withdrawn or ran out.",
        "На эту просьбу уже ответили, её отозвали или её срок вышел.",
    ),
    ("Time zone", "Часовой пояс"),
    (
        "What your assistants ask to do. Nothing happens until you approve it here.",
        "Что просят сделать ваши ассистенты. Ничего не произойдёт, пока вы не подтвердите это здесь.",
    ),
    ("When", "Когда"),
    ("Will be notified: {names}", "Получат уведомление: {names}"),
    ("in progress", "выполняется"),
    ("not done", "не выполнено"),
    ("ran out", "истекло"),
    ("rejected", "отклонено"),
    ("waits until {when}", "ждёт до {when}"),
    ("withdrawn", "отозвано"),
    ("yes", "да"),
    (
        "{name} asks for your approval",
        "{name} просит вашего согласия",
    ),
    ("not done yet", "не сделано"),
    ("Backlog", "Бэклог"),
    ("In review", "На проверке"),
    ("Testing", "Тестирование"),
    ("passed", "успешно"),
    ("failed", "неуспешно"),
    ("passed in part", "успешно частично"),
    ("Place in the list", "Место в списке"),
    ("another place", "другое место"),
    ("Start time", "Начало"),
    ("End time", "Окончание"),
    ("Priority level", "Приоритет"),
    ("done", "выполнено"),
    ("none", "нет"),
    ("Assistant\u{2019}s work", "Работа ассистента"),
    ("Take it back", "Забрать"),
    ("In the way: {why}", "Что мешает: {why}"),
    (
        "What it is about was changed after the assistant asked. Let it ask again.",
        "С тех пор как ассистент попросил, это изменили. Пусть попросит ещё раз.",
    ),
    ("When it counts as done", "Когда считается готовой"),
    ("Last check: passed", "Последняя проверка: успешно"),
    ("Last check: failed", "Последняя проверка: неуспешно"),
    (
        "Last check: passed in part",
        "Последняя проверка: успешно частично",
    ),
    (
        "Only those who may change this task take it back.",
        "Забрать задачу может только тот, кто может её менять.",
    ),
    (
        "The hub could not be reached: the assistant still has the task.",
        "Нет связи с хабом: задача пока остаётся у ассистента.",
    ),
    (
        "Accept or decline it in Tasks",
        "Принять или отклонить можно в Задачах",
    ),
    (
        "You are in \u{201C}{name}\u{201D} now. It is in the menu on the left.",
        "Теперь вы в \u{ab}{name}\u{bb}. Оно в меню слева.",
    ),
    (
        "The board \u{201C}{name}\u{201D} is open to you now",
        "Доска \u{ab}{name}\u{bb} теперь вам открыта",
    ),
    ("The invitation is declined", "Приглашение отклонено"),
    // A space handed over, in the site's words.
    ("Leave workspace", "Выйти из пространства"),
    ("Leave board", "Выйти из доски"),
    ("Leave", "Выйти"),
    (
        "You will no longer be a member of \u{201C}{place}\u{201D}.",
        "Вы больше не будете участником пространства «{place}».",
    ),
    (
        "You will no longer see \u{201C}{place}\u{201D}.",
        "Вы больше не будете видеть «{place}».",
    ),
    (
        "Its lists disappear from all your devices. Everyone else keeps everything, but tasks are no longer assigned to you. Only a new invitation brings you back.",
        "Его списки пропадут у вас на всех устройствах. У остальных участников всё сохранится, но задачи останутся без вас как исполнителя. Вернуться можно только по новому приглашению.",
    ),
    (
        "It disappears from all your devices. Everyone else keeps everything, but tasks are no longer assigned to you. Only a new invitation brings you back.",
        "Доска пропадёт у вас на всех устройствах. У остальных участников всё сохранится, но задачи останутся без вас как исполнителя. Вернуться можно только по новому приглашению.",
    ),
    ("You left the workspace", "Вы вышли из пространства"),
    ("You left the board", "Вы вышли из доски"),
    (
        "Couldn\u{2019}t leave. Try again.",
        "Не удалось выйти. Попробуйте ещё раз.",
    ),
    ("Hand over ownership", "Передать права владельца"),
    (
        "Who becomes the owner of \u{201C}{place}\u{201D}? If they agree, you become an editor: you can no \
         longer invite or remove people, or rename or delete the space, and only the new owner can give \
         this back. Lists, tasks and files stay as they are.",
        "Кто станет владельцем пространства \u{ab}{place}\u{bb}? Если этот человек согласится, вы станете \
         редактором: не сможете приглашать и убирать людей, переименовать или удалить пространство. Вернуть \
         права сможет только новый владелец. Списки, задачи и файлы не изменятся.",
    ),
    (
        "{name} becomes the owner of \u{201C}{place}\u{201D} if they agree. Until then you own it. The offer \
         lasts until {day}.",
        "{name} получит права владельца в \u{ab}{place}\u{bb}, если согласится. До ответа владелец вы. \
         Предложение действует до {day}.",
    ),
    (
        "I understand that I stop being the owner",
        "Понимаю, что перестану быть владельцем",
    ),
    ("Offer ownership", "Предложить права"),
    ("Cancel the offer", "Отменить предложение"),
    (
        "Choose who becomes the owner",
        "Выберите, кто станет владельцем",
    ),
    (
        "Offered. You stay the owner until they agree.",
        "Предложение отправлено. До согласия владелец вы.",
    ),
    (
        "The offer is taken back. You stay the owner.",
        "Предложение отменено. Владелец по-прежнему вы.",
    ),
    (
        "{name} offers to make you the owner of \u{201C}{place}\u{201D}",
        "{name} предлагает вам стать владельцем \u{ab}{place}\u{bb}",
    ),
    (
        "{name} offers to make you the owner",
        "{name} предлагает вам стать владельцем",
    ),
    ("Become the owner", "Стать владельцем"),
    (
        "You are now the owner of \u{201C}{name}\u{201D}",
        "Теперь вы владелец \u{ab}{name}\u{bb}",
    ),
    (
        "You did not take the space. Its owner is told.",
        "Вы отказались. Владелец узнает об этом.",
    ),
    (
        "It is no longer there: taken back or run out.",
        "Этого уже нет: отменили или вышел срок.",
    ),
    (
        "{name} is now the owner of \u{201C}{place}\u{201D}",
        "{name} теперь владеет \u{ab}{place}\u{bb}",
    ),
    ("You are an editor there", "Вы там редактор"),
    (
        "{name} did not take \u{201C}{place}\u{201D}",
        "{name}: отказ от прав владельца \u{ab}{place}\u{bb}",
    ),
    ("You still own it", "Владелец по-прежнему вы"),
    ("You are invited", "Вас приглашают"),
    ("{name} invites you", "{name} приглашает вас"),
    ("Space", "Пространство"),
    (
        "The hub did not take the answer. Try again.",
        "Сервер не принял ответ. Попробуйте ещё раз.",
    ),
    ("New list", "Новый список"),
    ("Type a name first", "Сначала введите название"),
    (
        "Made-up tasks for a preview. Changes stay in this window and nothing is sent to your devices.",
        "Вымышленные задачи для предпросмотра. Изменения остаются в этом окне и не уходят на ваши устройства.",
    ),
    ("Board", "Доска"),
    ("Set up columns", "Создать колонки"),
    ("Workspace name\u{2026}", "Название пространства\u{2026}"),
    ("List", "Список"),
    ("Suggestions", "Предложения"),
    ("This page", "Эта страница"),
    (
        "Open Tasks on this page",
        "Открывать задачи на этой странице",
    ),
    ("Filter\u{2026}", "Фильтр\u{2026}"),
    ("3 days", "3 дня"),
    ("Month", "Месяц"),
    ("Days shown", "Сколько дней показать"),
    ("Filter", "Фильтр"),
    ("Filter of this page", "Фильтр этой страницы"),
    ("Add a task to My day", "Добавить задачу в «Мой день»"),
    (
        "Add a task · tomorrow 09:30 #work @pc",
        "Добавить задачу · завтра 09:30 #работа @пк",
    ),
    (
        "Add a task \u{2014} the title is all it needs",
        "Добавить задачу \u{2014} нужно только название",
    ),
    ("Type a title first", "Сначала введите название"),
    ("A task needs a title", "У задачи должно быть название"),
    ("Nothing left for today", "На сегодня ничего не осталось"),
    (
        "Pick tasks from Suggestions; nothing is added for you.",
        "Выберите задачи в «Предложениях»; сами они не добавляются.",
    ),
    (
        "Open Suggestions to pick what to do today, or add a task above.",
        "Откройте «Предложения», чтобы выбрать дела на сегодня, или добавьте задачу выше.",
    ),
    (
        "The other tasks are in All tasks.",
        "Остальные задачи — во «Всех задачах».",
    ),
    (
        "Add what you want to do today above.",
        "Добавьте выше то, что хотите сделать сегодня.",
    ),
    (
        "Nothing matches the filter",
        "Под фильтр ничего не подходит",
    ),
    (
        "Choose another filter, or show everything.",
        "Выберите другой фильтр или покажите всё.",
    ),
    ("No tasks here yet", "Здесь пока нет задач"),
    (
        "Type a title above to add one.",
        "Введите название выше, чтобы добавить задачу.",
    ),
    ("Tomorrow", "Завтра"),
    ("Upcoming", "Предстоящие"),
    ("No date", "Без срока"),
    ("Add task", "Добавить задачу"),
    ("Add column", "Добавить колонку"),
    ("Column name", "Название колонки"),
    ("Rename column", "Переименовать колонку"),
    ("Move the column left", "Сдвинуть колонку влево"),
    ("Move the column right", "Сдвинуть колонку вправо"),
    ("Delete column\u{2026}", "Удалить колонку\u{2026}"),
    ("Delete this column?", "Удалить эту колонку?"),
    ("Its 1 task moves to", "Её 1 задача перейдёт в"),
    ("Its {n} tasks move to", "Её задачи ({n}) перейдут в"),
    ("Column deleted:", "Колонка удалена:"),
    ("This column can't be deleted", "Эту колонку нельзя удалить"),
    (
        "This board's tasks go to its first column.",
        "Задачи доски попадут в её первую колонку.",
    ),
    ("All day", "Весь день"),
    ("Add due date", "Указать срок"),
    ("Due", "Срок"),
    ("Remind me", "Напомнить"),
    ("Repeat", "Повтор"),
    (
        "Preview: the reminder is saved in this window only. Ondaero won't send a notification for it.",
        "Предпросмотр: напоминание сохранено только в этом окне. Ondaero не пришлёт по нему уведомление.",
    ),
    ("In My day", "В «Моём дне»"),
    ("Add to My day", "Добавить в «Мой день»"),
    // Said by a screen reader where a button has only its icon.
    ("Remove tag", "Убрать тег"),
    ("Add tag", "Добавить тег"),
    ("Note", "Заметка"),
    ("Link address", "Адрес ссылки"),
    ("Clear the due date", "Убрать срок"),
    ("Turn the reminder off", "Выключить напоминание"),
    ("Width of the lists", "Ширина списков"),
    ("Width of the task", "Ширина задачи"),
    ("Columns to the left", "Колонки слева"),
    ("Columns to the right", "Колонки справа"),
    ("Show or hide the sections", "Показать или скрыть разделы"),
    ("Remove from My day", "Убрать из «Моего дня»"),
    ("+ Tag", "+ Тег"),
    ("Tag", "Тег"),
    ("Tags", "Теги"),
    ("New tag\u{2026}", "Новый тег\u{2026}"),
    ("Notes", "Заметки"),
    ("Add a note", "Добавить заметку"),
    ("Subtasks", "Подзадачи"),
    ("Subtask", "Подзадача"),
    ("Add subtask", "Добавить подзадачу"),
    ("Own order", "Свой порядок"),
    ("now", "сейчас"),
    ("7 days", "7 дней"),
    (
        "Drag to change the width. A double click brings the usual one back",
        "Потяните, чтобы изменить ширину. Двойной щелчок вернёт обычную",
    ),
    ("Arrow keys change the width", "Стрелки меняют ширину"),
    ("Session", "Сессия"),
    ("Opus week", "Opus за неделю"),
    ("HH:MM", "ЧЧ:ММ"),
    ("What Claude answers with", "Чем отвечает Claude"),
    (
        "What ChatGPT answers with, quickly",
        "Чем отвечает ChatGPT: быстрая модель",
    ),
    ("What Antigravity answers with", "Чем отвечает Antigravity"),
    ("Codex\u{2019}s default", "Как в Codex"),
    ("Antigravity\u{2019}s default", "Как в Antigravity"),
    ("More:", "Ещё:"),
    (
        "On: drag tasks into any order. Press to sort by date again",
        "Включено: перетаскивайте задачи как удобно. Нажмите, чтобы вернуть порядок по сроку",
    ),
    (
        "Arrange the tasks yourself by dragging them",
        "Расставить задачи самому, перетаскивая их",
    ),
    (
        "Overdue and upcoming tasks to choose for today",
        "Просроченные и ближайшие задачи: выберите, что сделать сегодня",
    ),
    (
        "Tasks shown when you unlock a PC",
        "Задачи, которые показываются при входе на ПК",
    ),
    (
        "Tasks shown when you unlock a phone",
        "Задачи, которые показываются при разблокировке телефона",
    ),
    (
        "Shows this task when you unlock a PC",
        "Показывать эту задачу при входе на ПК",
    ),
    (
        "Shows this task when you unlock a phone",
        "Показывать эту задачу при разблокировке телефона",
    ),
    (
        "Your plan for today. The due date stays as it is",
        "План на сегодня. Срок задачи не меняется",
    ),
    (
        "Keeps the task at the top of its list and in My day",
        "Держит задачу вверху списка и в «Моём дне»",
    ),
    (
        "Save what the filter shows as a view in the menu",
        "Сохранить выбранное фильтром как подборку в меню",
    ),
    ("Only you see these lists", "Эти списки видите только вы"),
    (
        "Your own order: drag the tasks to where you want them",
        "Свой порядок: перетащите задачи туда, где они нужны",
    ),
    ("Sorted by date again", "Снова по сроку"),
    (
        "Tasks are sorted by date here. To arrange them yourself, press \u{201C}Own order\u{201D} above",
        "Здесь порядок по сроку. Чтобы расставить самому, нажмите «Свой порядок» сверху",
    ),
    ("Saved as you type", "Сохраняется само"),
    (
        "Add a note, a photo or a file",
        "Добавьте заметку, фото или файл",
    ),
    ("No note", "Заметки нет"),
    ("Words:", "слов:"),
    ("Undo (Ctrl+Z)", "Отменить (Ctrl+Z)"),
    ("Redo (Ctrl+Y)", "Вернуть (Ctrl+Y)"),
    ("Large heading", "Крупный заголовок"),
    ("Heading", "Заголовок"),
    ("Small heading", "Мелкий заголовок"),
    ("Bold (Ctrl+B)", "Жирный (Ctrl+B)"),
    ("Italic (Ctrl+I)", "Курсив (Ctrl+I)"),
    ("Underline (Ctrl+U)", "Подчёркнутый (Ctrl+U)"),
    ("Strikethrough", "Зачёркнутый"),
    ("Highlight", "Выделить цветом"),
    ("Clear formatting", "Убрать оформление"),
    ("Bulleted list", "Список с точками"),
    ("Numbered list", "Нумерованный список"),
    ("Checklist", "Список с галочками"),
    ("Quote", "Цитата"),
    ("Link (Ctrl+K)", "Ссылка (Ctrl+K)"),
    ("Insert a table", "Вставить таблицу"),
    ("Dividing line", "Линия-разделитель"),
    ("Photo or file", "Фото или файл"),
    ("Add row", "Добавить строку"),
    ("Delete row", "Удалить строку"),
    ("Delete column", "Удалить колонку"),
    ("Delete table", "Удалить таблицу"),
    ("Address, like ondaero.com", "Адрес, например ondaero.com"),
    (
        "This address can\u{2019}t be opened. Check it",
        "Такой адрес не откроется. Проверьте его",
    ),
    (
        "The note is as long as it can be",
        "Заметка уже самой большой длины",
    ),
    ("Remove from the note", "Убрать из заметки"),
    ("Larger", "Больше"),
    ("This file was deleted", "Этот файл удалён"),
    (
        "The picture could not be loaded",
        "Не удалось загрузить фото",
    ),
    (
        "The picture could not be loaded. Press to open the file",
        "Фото не загрузилось. Нажмите, чтобы открыть файл",
    ),
    ("Loading", "Загружается"),
    ("Loading\u{2026}", "Загрузка\u{2026}"),
    ("Close", "Закрыть"),
    ("Save to Downloads", "Сохранить в «Загрузки»"),
    ("Saving to Downloads:", "Сохраняется в «Загрузки»:"),
    ("Saved to Downloads:", "Сохранено в «Загрузки»:"),
    ("Open in another program", "Открыть в другой программе"),
    ("Zoom in", "Увеличить"),
    ("Zoom out", "Уменьшить"),
    ("Previous picture", "Предыдущее фото"),
    ("Next picture", "Следующее фото"),
    ("Picture", "Снимок"),
    ("Subtasks added:", "Добавлено подзадач:"),
    ("Did not fit, 100 at most:", "Не поместилось, предел 100:"),
    (
        "A task takes 100 subtasks at most",
        "В задаче может быть не больше 100 подзадач",
    ),
    (
        "A task takes 20 tags at most",
        "В задаче может быть не больше 20 тегов",
    ),
    (
        "It did not all fit. The most characters here:",
        "Поместилось не всё. Предел знаков здесь:",
    ),
    (
        "It did not all fit: this is as long as it can be",
        "Поместилось не всё: длиннее здесь нельзя",
    ),
    (
        "Drop the files to add them to the task",
        "Отпустите, чтобы добавить к задаче",
    ),
    (
        "A folder can\u{2019}t be added. Add the files in it",
        "Папку добавить нельзя. Добавьте файлы из неё",
    ),
    ("Sending files:", "Отправляются файлы:"),
    (
        "Your tasks show here once this computer reaches it.",
        "Задачи появятся здесь, когда компьютер до него достучится.",
    ),
    (
        "Not connected to the hub. Changes made now are sent once it is back.",
        "Нет связи с сервером. Изменения уйдут, когда она вернётся.",
    ),
    ("People:", "Участников:"),
    ("Pin", "Закрепить"),
    ("Pin at the top", "Закрепить наверху"),
    ("Hidden", "Скрытые"),
    ("Hide from me", "Скрыть у меня"),
    (
        "Couldn\u{2019}t change what is shown. Try again.",
        "Не удалось изменить, что показывать. Попробуйте ещё раз.",
    ),
    ("Bring back to the menu", "Вернуть в меню"),
    ("Press to bring back", "Нажмите, чтобы вернуть"),
    ("the whole space", "всё пространство"),
    ("Show in All tasks", "Показывать во «Всех задачах»"),
    ("Leave out of All tasks", "Не показывать во «Всех задачах»"),
    (
        "Not shown in All tasks",
        "Не показывается во «Всех задачах»",
    ),
    ("Not shown:", "Не показано списков:"),
    ("What to show", "Что показывать"),
    ("From the lists you chose", "Из списков, которые вы выбрали"),
    ("What to show\u{2026}", "Что показывать…"),
    (
        "Hidden from you only. Press to bring something back",
        "Скрыто только у вас. Нажмите, чтобы что-нибудь вернуть",
    ),
    (
        "Lists left out of All tasks. Press to choose",
        "Списки, которых нет во «Всех задачах». Нажмите, чтобы выбрать",
    ),
    (
        "is hidden from you. To bring it back: Hidden, in the menu on the left",
        "больше не показывается у вас. Вернуть: «Скрытые» в меню слева",
    ),
    ("Pinned lists", "Закреплённые списки"),
    ("Move up", "Выше"),
    ("Move down", "Ниже"),
    ("Fold all", "Свернуть все"),
    ("Remember open spaces", "Запоминать открытые пространства"),
    ("Unpin", "Открепить"),
    ("Nobody", "Никому"),
    ("Assigned to", "Исполнители"),
    (
        "You can only view this space: changes made here are not kept.",
        "В этом пространстве вы только смотрите: изменения не сохранятся.",
    ),
    ("Add file", "Добавить файл"),
    (
        "Give to Claude Code or Codex",
        "Поручить Claude Code или Codex",
    ),
    ("Give this task to an agent", "Поручить задачу агенту"),
    ("{who} is working on it", "{who} работает над задачей"),
    (
        "It asks in its window when it needs you",
        "Если понадобитесь вы, он спросит в своём окне",
    ),
    ("{who} finished", "{who}: работа закончена"),
    (
        "{who} was closed before it finished",
        "Окно {who} закрыли до конца работы",
    ),
    (
        "To add something, write to it in its window, which is still open",
        "Если нужно что-то ещё, напишите ему в его окне: оно открыто",
    ),
    (
        "What it changed in the folder is still there",
        "То, что он успел изменить в папке, осталось",
    ),
    ("Add to comments", "Добавить в комментарии"),
    ("Give again", "Поручить снова"),
    (
        "Its words are in the comments. Check the work before you mark it done",
        "Итог в комментариях. Проверьте работу, прежде чем отметить задачу выполненной",
    ),
    ("Not on this computer", "Нет на этом компьютере"),
    ("Will ask you to sign in", "Попросит войти"),
    ("On this computer", "Есть на этом компьютере"),
    ("Folder:", "Папка:"),
    ("Choose the project's folder", "Выберите папку проекта"),
    (
        "Choose the project's folder first",
        "Сначала выберите папку проекта",
    ),
    (
        "It may change files in this folder. Its window opens, and it asks you there and on the island",
        "Он сможет менять файлы в этой папке. Откроется его окно; вопросы придут туда и на остров",
    ),
    (
        "It may change files in this folder. Turn on its alerts in Settings, or Ondaero will not hear when it is done",
        "Он сможет менять файлы в этой папке. Включите его уведомления в Настройках, иначе Ondaero не узнает, что он закончил",
    ),
    ("It will be told:", "Он получит:"),
    (
        "It is not on this computer. Install it or choose the other one",
        "Его нет на этом компьютере. Установите его или выберите другого",
    ),
    ("It is not on this computer", "Его нет на этом компьютере"),
    ("It is being worked on already", "Над задачей уже работают"),
    (
        "Another agent is at work in this folder. Wait for it or choose another",
        "В этой папке уже работает другой агент. Дождитесь его или выберите другую",
    ),
    ("Its window is open already", "Его окно уже открыто"),
    ("It could not be started", "Не удалось запустить"),
    (
        "This folder is not there any more. Choose another",
        "Этой папки больше нет. Выберите другую",
    ),
    (
        "Choose the project's own folder, not the whole disk",
        "Выберите папку самого проекта, а не весь диск",
    ),
    (
        "Do this task in this folder.",
        "Выполни эту задачу в этой папке.",
    ),
    ("Steps:", "Шаги:"),
    (
        "Ask before you publish, send or delete anything, or change anything outside this folder. End with a short summary: what changed, what you checked and how, what is left. A person will check it.",
        "Спроси, прежде чем что-то публиковать, отправлять, удалять или менять вне этой папки. В конце коротко напиши: что изменилось, что и как ты проверил, что осталось. Работу проверит человек.",
    ),
    ("Open task", "Открыть задачу"),
    ("Comments", "Комментарии"),
    ("Write a comment", "Написать комментарий"),
    ("AI", "ИИ"),
    ("API key", "ключ API"),
    ("Sending", "Отправляю"),
    ("Opening", "Открываю"),
    ("me", "я"),
    ("Reminder set for", "Напоминание для"),
    (
        "The hub reminds you on your devices.",
        "Сервер напомнит на ваших устройствах.",
    ),
    (
        "The file is too big for the hub: 25 MB a file, 100 MB a task.",
        "Файл слишком большой: не больше 25 МБ на файл и 100 МБ на задачу.",
    ),
    (
        "Only those who may change this task put files on it.",
        "Файлы добавляют только те, кто может менять задачу.",
    ),
    (
        "The hub could not be reached. Try again when it is back.",
        "Сервер недоступен. Попробуйте, когда связь вернётся.",
    ),
    ("The hub did not take the file.", "Сервер не принял файл."),
    ("File added:", "Файл добавлен:"),
    (
        "The file is no longer where it was. Add it again.",
        "Файла больше нет на прежнем месте. Добавьте его заново.",
    ),
    (
        "Not connected to the hub. Waiting to be sent: {n}. It goes by itself once the hub is back, and closing the app loses nothing.",
        "Нет связи с сервером. Ждут отправки: {n}. Всё уйдёт само, когда связь вернётся. Программу можно закрыть, ничего не потеряется.",
    ),
    (
        "\u{201C}{name}\u{201D} was renamed on another device too. Yours stays. The name there was \u{201C}{theirs}\u{201D}.",
        "Задачу «{name}» переименовали и на другом устройстве. Осталось ваше название. Там было «{theirs}».",
    ),
    (
        "The note of \u{201C}{name}\u{201D} was changed on another device too. Both versions are in it.",
        "Заметку задачи «{name}» изменили и на другом устройстве. В ней остались оба варианта.",
    ),
    (
        "The server has not confirmed the last change. So far only this computer has it.",
        "Сервер не подтвердил последнее изменение. Пока оно есть только на этом компьютере.",
    ),
    ("Send again", "Отправить снова"),
    ("As on the server", "Вернуть как на сервере"),
    ("Waits its turn", "Ждёт очереди"),
    ("Delete the file?", "Удалить файл?"),
    ("Delete the comment?", "Удалить комментарий?"),
    (
        "It disappears for everyone who sees this task. This can't be undone.",
        "Он исчезнет у всех, кто видит задачу. Вернуть его нельзя.",
    ),
    (
        "Everyone who sees this task loses it. This can't be undone.",
        "Файл исчезнет у всех, кто видит эту задачу. Вернуть его нельзя.",
    ),
    ("Assigned to you:", "Вам назначили:"),
    ("Mark as done", "Выполнено"),
    ("Mark as not done", "Не выполнено"),
    ("Delete", "Удалить"),
    (
        "Overdue, due today and soon. Press + to add one to My day; nothing is added by itself.",
        "Просроченные, на сегодня и ближайшие. Нажмите +, чтобы добавить в «Мой день»; само ничего не добавляется.",
    ),
    ("Nothing to suggest right now.", "Сейчас предложить нечего."),
    ("This evening", "Сегодня вечером"),
    ("Tomorrow morning", "Завтра утром"),
    ("Pick date and time\u{2026}", "Выбрать дату и время\u{2026}"),
    ("Turn off", "Выключить"),
    ("Next week", "На следующей неделе"),
    ("No due date", "Без срока"),
    ("Move to", "Перенести в"),
    ("Select several", "Выбрать несколько"),
    ("Select all", "Выбрать все"),
    ("Selected:", "Выбрано:"),
    ("Tick the tasks", "Отметьте задачи"),
    (
        "Some of these tasks are only yours to look at",
        "Среди выбранных есть задачи, которые вам можно только смотреть",
    ),
    ("Tasks changed:", "Изменено задач:"),
    (
        "Tasks put back as they were:",
        "Возвращено как было, задач:",
    ),
    ("These tasks are like that already", "Эти задачи уже такие"),
    ("Does not repeat", "Не повторять"),
    ("Every day", "Каждый день"),
    ("Weekdays", "По будням"),
    ("Every", "Раз в"),
    ("Every {count} {unit}", "Раз в {count} {unit}"),
    ("{count} left", "осталось: {count}"),
    ("until {day}", "до {day}"),
    ("More often", "Чаще"),
    ("Less often", "Реже"),
    ("One time less", "На один раз меньше"),
    ("One time more", "На один раз больше"),
    (
        "Complete the task, and the next one appears by itself with a new due date.",
        "Выполните задачу, и следующая появится сама, с новым сроком.",
    ),
    ("Count from", "Считать"),
    ("The due date", "От срока задачи"),
    ("When to stop", "Когда закончить"),
    ("The day it was done", "От дня, когда выполнена"),
    ("Never", "Никогда"),
    ("Choose the last day", "Выбрать последний день"),
    ("After a number of times", "После нескольких раз"),
    (
        "When you complete this task, the next one appears. Due: {day}.",
        "Когда выполните эту задачу, появится следующая. Срок: {day}.",
    ),
    (
        "This is the last one: no other follows.",
        "Это последний раз: следующей не будет.",
    ),
    ("Last day", "Последний день"),
    ("Reminds", "Напоминать"),
    ("Once", "Один раз"),
    ("Next: {day}", "Следующая: {day}"),
    ("Every week", "Каждую неделю"),
    ("Every month", "Каждый месяц"),
    ("Every year", "Каждый год"),
    ("Due today", "Срок — сегодня"),
    ("Due tomorrow", "Срок — завтра"),
    ("Due in a week", "Срок — через неделю"),
    ("Task priority", "Приоритет"),
    ("No priority", "Без приоритета"),
    (
        "The link could not be copied. Try again.",
        "Ссылку не удалось скопировать. Попробуйте ещё раз.",
    ),
    (
        "Only those who may change this task mark it.",
        "Помечать задачу могут только те, кто может её менять.",
    ),
    (
        "Your change of \u{201C}{name}\u{201D} was not saved: you may no longer change this task.",
        "Правка задачи «{name}» не сохранилась: её вам больше нельзя менять.",
    ),
    (
        "Your change of \u{201C}{name}\u{201D} was not saved: the task was deleted or is not open to your account.",
        "Правка задачи «{name}» не сохранилась: задача удалена или не открыта для вашего аккаунта.",
    ),
    (
        "The hub did not take the mark: the task is as it was.",
        "Сервер не принял пометку: задача осталась прежней.",
    ),
    ("Hot", "Горячие"),
    ("Yes", "Да"),
    ("No", "Нет"),
    ("Hot tasks", "Горячие задачи"),
    ("Hot task", "Горячая"),
    ("Mark as hot", "Сделать горячей"),
    ("Not hot any more", "Убрать из горячих"),
    ("What cannot wait?", "Что не может ждать?"),
    (
        "Everyone who sees the task will find it among the hot ones",
        "Все, кто видит задачу, найдут её среди горячих",
    ),
    ("What to do first", "Что сделать в первую очередь"),
    ("No hot tasks now", "Сейчас горячих задач нет"),
    (
        "Mark one in its menu or in the open task.",
        "Пометить задачу можно в её меню или в самой открытой задаче.",
    ),
    ("On PC unlock", "Показать при входе на ПК"),
    ("On phone unlock", "Показать при разблокировке телефона"),
    ("Remove a tag first", "Сначала удалите один тег"),
    ("Remind me this evening", "Напомнить сегодня вечером"),
    ("When it is due", "В срок"),
    ("30 minutes before", "За 30 минут"),
    ("An hour before", "За час"),
    ("A day before", "За сутки"),
    ("{n} days before", "За {n} дн."),
    ("{n} h before", "За {n} ч"),
    ("{n} min before", "За {n} мин"),
    ("Move to the next column", "В следующую колонку"),
    ("Move to the previous column", "В предыдущую колонку"),
    ("Column", "Колонка"),
    ("No comments yet", "Пока нет комментариев"),
    ("Unassigned", "Без исполнителя"),
    ("Invite to board", "Пригласить на доску"),
    ("Reset filters", "Сбросить фильтры"),
    ("Board only", "Только доска"),
    ("Entire team", "Вся команда"),
    ("Choose a board", "Выберите доску"),
    ("No writable boards", "Нет доступных для записи досок"),
    ("Add to", "Добавить в"),
    ("Everything", "Всё"),
    // Of people, not of things.
    ("Everyone", "Все"),
    ("Not done", "Активные"),
    ("Completed only", "Выполненные"),
    ("Overdue", "Просрочено"),
    ("Set a time", "Указать время"),
    ("Remind me on", "Напомнить"),
    ("Due on", "Срок:"),
    ("Save", "Сохранить"),
    ("Clear", "Очистить"),
    ("Save as a view", "Сохранить как подборку"),
    ("It will show:", "В ней будет:"),
    (
        "You will find it in the menu, under Views, on this computer.",
        "Она появится в меню слева, в разделе «Подборки», на этом компьютере.",
    ),
    (
        "You will find it in the menu, under Views, on all of your devices.",
        "Она появится в меню слева, в разделе «Подборки», на всех ваших устройствах.",
    ),
    (
        "This view was deleted on another device",
        "Эту подборку удалили на другом устройстве",
    ),
    (
        "The hub did not take the change of the view. It will be sent again.",
        "Сервер не принял изменение подборки. Оно будет отправлено ещё раз.",
    ),
    ("done today", "выполнено сегодня"),
    ("from", "с"),
    ("to", "по"),
    ("done in the last 7 days", "выполнено за 7 дней"),
    ("done in the last 30 days", "выполнено за 30 дней"),
    ("View name", "Название подборки"),
    ("Rename view", "Переименовать подборку"),
    ("Rename view\u{2026}", "Переименовать подборку\u{2026}"),
    ("Delete view", "Удалить подборку"),
    (
        "View deleted. Its tasks are where they were.",
        "Подборка удалена. Сами задачи остались на месте.",
    ),
    (
        "Saved. It is in the menu, under Views.",
        "Сохранено. Подборка теперь в меню слева.",
    ),
    (
        "Choose what to show with Filter, then press \u{201C}Save as a view\u{201D}",
        "Выберите нужное кнопкой «Фильтр», затем нажмите «Сохранить как подборку»",
    ),
    (
        "This view does not show it",
        "Под эту подборку задача не подходит",
    ),
    (
        "This space is no longer open to you",
        "Это пространство вам больше не доступно",
    ),
    ("Nothing here now", "Сейчас здесь пусто"),
    (
        "Tasks that fit this view show here by themselves.",
        "Подходящие задачи появятся здесь сами.",
    ),
    (
        "Only the newest comments are shown. Add a word to narrow it down.",
        "Комментарии показаны только самые новые. Добавьте слово, чтобы уточнить.",
    ),
    (
        "Comments were not searched: no connection to the hub.",
        "В комментариях поискать не удалось: нет связи с сервером.",
    ),
    ("Everywhere", "Везде"),
    ("In this list", "В этом списке"),
    ("In comments and reports", "В комментариях и отчётах"),
    ("Looking in comments\u{2026}", "Ищу в комментариях\u{2026}"),
    ("Create", "Создать"),
    ("New task", "Новая задача"),
    ("Task title", "Название задачи"),
    ("Goes to", "Попадёт в"),
    ("By due date", "По сроку"),
    ("Groups", "Группы"),
    ("No groups", "Без групп"),
    (
        "The list \u{201C}{name}\u{201D} was deleted.",
        "Список «{name}» удалили.",
    ),
    (
        "\u{201C}{name}\u{201D} was deleted or you were removed from it.",
        "Доску «{name}» удалили или вас из неё убрали.",
    ),
    (
        "The space \u{201C}{name}\u{201D} was deleted or you were removed from it.",
        "Пространство «{name}» удалили или вас из него убрали.",
    ),
    ("By column", "По колонкам"),
    ("By person", "По людям"),
    ("By priority", "По приоритету"),
    ("Sorted by priority", "Порядок по приоритету"),
    (
        "This task was deleted or is not open to your account",
        "Эта задача удалена или не открыта для вашего аккаунта",
    ),
    (
        "The task opens once Ondaero is signed in and connected",
        "Задача откроется, как только программа войдёт в аккаунт и подключится",
    ),
    ("New task from {name}", "Новая задача от {name}"),
    (
        "Someone gives you a task or comments on yours",
        "Вам поручили задачу или написали в вашей",
    ),
    (
        "How the tasks follow one another",
        "В каком порядке идут задачи",
    ),
    (
        "Tasks are sorted by priority here. To arrange them yourself, choose \u{201C}Own order\u{201D} above",
        "Здесь порядок по приоритету. Чтобы расставить самому, выберите «Свой порядок» сверху",
    ),
    ("Former member", "Бывший участник"),
    (
        "What the tasks are put together by",
        "По чему задачи собраны вместе",
    ),
    (
        "Search lists, tasks, notes and tags",
        "Поиск по спискам, задачам, заметкам и меткам",
    ),
    (
        "Type to search. Enter opens the first result, Esc closes.",
        "Начните вводить. Enter откроет первый результат, Esc закроет.",
    ),
    ("No results", "Ничего не найдено"),
    (
        "Try another word or a part of one.",
        "Попробуйте другое слово или его часть.",
    ),
    ("Completed", "Выполнено"),
    ("Open again", "Снова открыта"),
    ("Nothing new", "Ничего нового"),
    ("Theme", "Тема"),
    ("As Windows", "Как в Windows"),
    (
        "Buttons, marks and tints, in this window and the Dock",
        "Кнопки, отметки и оттенки в этом окне и в острове",
    ),
    ("Blue", "Синий"),
    ("Green", "Зелёный"),
    ("Indigo", "Индиго"),
    ("Orange", "Оранжевый"),
    ("Pink", "Розовый"),
    ("Light", "Светлая"),
    ("General", "Общие"),
    ("Window", "Окно"),
    (
        "Light or dark for Tasks and Settings",
        "Светлые или тёмные «Задачи» и «Настройки»",
    ),
    ("Start page", "Начальная страница"),
    (
        "The view Tasks shows first",
        "Что «Задачи» показывают при открытии",
    ),
    ("Show completed tasks", "Показывать выполненные"),
    (
        "Off: done tasks stay until the day ends, then leave the lists",
        "Если выключено, выполненные видны до конца дня, потом скрываются",
    ),
    ("Task deleted", "Задача удалена"),
    ("Tasks deleted:", "Удалено задач:"),
    (
        "Only those who may change these tasks delete them",
        "Удалять задачи могут только те, кто может их менять",
    ),
    ("It was deleted meanwhile", "Её уже удалили"),
    ("Restored", "Восстановлено"),
    ("Rename", "Переименовать"),
    ("Rename list", "Переименовать список"),
    ("Delete list\u{2026}", "Удалить список\u{2026}"),
    ("It has no tasks.", "Задач в нём нет."),
    ("This can't be undone.", "Это нельзя отменить."),
    ("List deleted:", "Список удалён:"),
    ("This list can't be deleted", "Этот список нельзя удалить"),
    (
        "The hub did not delete the list: only its space's editors may",
        "Сервер не удалил список: это могут только редакторы пространства",
    ),
    (
        "The hub did not delete the list: it is your default list",
        "Сервер не удалил список: это ваш список по умолчанию",
    ),
    (
        "The hub could not delete the list. It is back as it was.",
        "Сервер не смог удалить список. Он вернулся как был.",
    ),
    ("Completed tasks cleared:", "Выполненных удалено:"),
    ("Added to", "Добавлено в"),
    ("Added to My day:", "В «Мой день»:"),
    ("Moved to", "Перенесено в"),
    ("Moved", "Перемещено"),
    ("Put back where it was", "Возвращено на место"),
    (
        "The hub did not keep the order: it is as it was.",
        "Сервер не сохранил порядок: он остался прежним.",
    ),
    (
        "You can no longer change this task",
        "Менять эту задачу вам больше нельзя",
    ),
    ("Reminder saved:", "Напоминание:"),
    ("Reminder saved for", "Напоминание для"),
    (
        "Preview only, no notification.",
        "Только предпросмотр, без уведомления.",
    ),
    ("Reminder turned off", "Напоминание выключено"),
    ("No completed tasks here", "Здесь нет выполненных задач"),
    (
        "Welcome to Tasks. These tasks are made up; changes stay in this window.",
        "Это «Задачи». Задачи вымышленные, изменения остаются в этом окне.",
    ),
    // The made-up tasks and lists.
    ("Personal errands", "Личные поручения"),
    ("Work projects", "Рабочие проекты"),
    ("Shopping list", "Список покупок"),
    ("Weekend trips", "Поездки на выходные"),
    ("Mountain cabin", "Домик в горах"),
    ("Music & gear", "Музыка и техника"),
    (
        "Home cooking: recipes to try before the holidays and the long weekend",
        "Домашняя кухня: рецепты, которые надо попробовать до праздников и длинных выходных",
    ),
    ("Side ideas", "Идеи на потом"),
    ("To do", "Сделать"),
    ("In progress", "В работе"),
    ("Ideas", "Идеи"),
    ("Booked", "Забронировано"),
    ("Packed", "Собрано"),
    ("Water the plants", "Полить цветы"),
    ("Pick up the dry cleaning", "Забрать вещи из химчистки"),
    (
        "Call the dentist about the check-up",
        "Позвонить стоматологу насчёт осмотра",
    ),
    ("Renew the library card", "Продлить читательский билет"),
    (
        "Draft the quarterly review deck",
        "Набросать слайды квартального отчёта",
    ),
    (
        "Reply to the supplier's quote",
        "Ответить на предложение поставщика",
    ),
    (
        "Plan the team offsite agenda",
        "Составить план выездной встречи команды",
    ),
    ("Tidy the shared drive", "Навести порядок на общем диске"),
    ("Oat milk", "Овсяное молоко"),
    ("Lemons", "Лимоны"),
    ("Coffee beans", "Кофе в зёрнах"),
    (
        "Compare train and bus prices",
        "Сравнить цены на поезд и автобус",
    ),
    (
        "Book the cabin for two nights",
        "Забронировать домик на две ночи",
    ),
    ("Pack the warm sleeping bag", "Взять тёплый спальник"),
    (
        "Check the weather in the hills",
        "Посмотреть погоду в горах",
    ),
    ("Restring the guitar", "Поменять струны на гитаре"),
    ("Sell the old headphones", "Продать старые наушники"),
    ("Try the lentil soup", "Попробовать чечевичный суп"),
    (
        "Numbers from the dashboard, three slides at most.",
        "Цифры с дашборда, не больше трёх слайдов.",
    ),
    ("Collect the numbers", "Собрать цифры"),
    ("Write the summary slide", "Написать итоговый слайд"),
    ("Priority", "Важно"),
    ("Team", "Команда"),
    ("Travel", "Поездки"),
    ("Music", "Музыка"),
    // File transfers and the language.
    ("Transfers", "Передачи"),
    ("No transfers yet", "Передач пока нет"),
    (
        "Send a file from the Files tab, or share one from your phone",
        "Отправьте файл со вкладки «Файлы» или поделитесь им с телефона",
    ),
    ("Not sent", "Не отправлено"),
    ("Not received", "Не получено"),
    ("Sent", "Отправлено"),
    ("Show in folder", "Показать в папке"),
    ("Language", "Язык"),
    (
        "As Windows' display language, or your choice",
        "Как язык интерфейса Windows или выбранный вами",
    ),
    // Pages and tabs.
    ("Home", "Главная"),
    ("Home server", "Домашний сервер"),
    ("Lyrics", "Текст песни"),
    ("Assistant", "Ассистент"),
    ("AI Assistant", "ИИ-ассистент"),
    ("AI Agents", "ИИ-агенты"),
    ("AI Usage", "Лимиты ИИ"),
    ("Usage", "Лимиты"),
    ("Notifications", "Уведомления"),
    ("Focus", "Фокус"),
    ("Reminders", "Задачи"),
    ("Calendar", "Календарь"),
    ("Clipboard", "Буфер обмена"),
    ("Files", "Файлы"),
    ("Who gets the file?", "Кому отправить файл?"),
    ("You take no files from", "Вы не принимаете файлы от"),
    (
        "Accept a file that can run a program?",
        "Принять файл, который может запустить программу?",
    ),
    ("Take no more files?", "Больше не принимать файлы?"),
    ("Send a file", "Отправить файл"),
    ("Send copied text", "Отправить текст"),
    ("Who gets the text?", "Кому отправить текст?"),
    ("Text", "Текст"),
    (
        "The clipboard is busy. Try again.",
        "Буфер обмена занят. Попробуйте ещё раз.",
    ),
    (
        "What is copied is marked private (a password, perhaps), so it is not sent.",
        "Скопированное помечено как личное (возможно, это пароль), поэтому не отправлено.",
    ),
    (
        "The copied text is too long to send. Send it as a file.",
        "Скопированный текст слишком длинный. Отправьте его файлом.",
    ),
    (
        "There is no text on the clipboard. Copy some first.",
        "В буфере обмена нет текста. Сначала скопируйте его.",
    ),
    ("{name} is on it", "В работе у {name}"),
    ("{name} waits for you", "{name} ждёт вас"),
    ("through {name}\u{2019}s account", "через аккаунт {name}"),
    ("Assigned: {name}", "Поручено: {name}"),
    ("Urgent", "Срочный"),
    ("Priority: {name}", "Приоритет: {name}"),
    ("High", "Высокий"),
    ("Normal", "Обычный"),
    ("Low", "Низкий"),
    ("Blocked", "Заблокировано"),
    (
        "{name} wants to send you text",
        "{name} хочет передать вам текст",
    ),
    (
        "Copy puts it on your clipboard",
        "Нажмите «Копировать», и он окажется в буфере обмена",
    ),
    (
        "Text from {name} is on your clipboard",
        "Текст в буфере обмена. Отправитель: {name}",
    ),
    ("Text from {name}", "Текст. Отправитель: {name}"),
    ("Text sent to {name}", "Текст отправлен: {name}"),
    ("Dock", "Остров на экране"),
    ("Show the Dock", "Показывать остров"),
    (
        "Off: Tasks and the icon by the clock stay; news comes from Windows",
        "Выкл.: останутся «Задачи» и значок у часов, а новости покажет Windows",
    ),
    ("Place", "Место"),
    (
        "Or drag the island to an edge of the screen",
        "Или перетащите остров к краю экрана",
    ),
    ("Top", "Сверху"),
    ("Left", "Слева"),
    ("Right", "Справа"),
    ("Bottom", "Снизу"),
    ("Blocked people", "Заблокированные"),
    (
        "Up to 25 MB each. The file is handed over only after the person accepts it; an offer waits for 24 hours.",
        "До 25 МБ каждый. Файл передаётся, только когда человек его примет; предложение ждёт ответа 24 часа.",
    ),
    ("Allow again", "Разрешить снова"),
    (
        "Nothing sent or received yet.",
        "Пока ничего не отправлено и не получено.",
    ),
    (
        "Sending to {name}\u{2026}",
        "Отправляю, кому: {name}\u{2026}",
    ),
    (
        "Files go to people you share a space or a board with. Invite someone first.",
        "Файлы можно отправлять тем, с кем у вас общее пространство или доска. Сначала пригласите кого-нибудь.",
    ),
    ("from {name}", "от: {name}"),
    (
        "Release to send to {name}",
        "Отпустите, чтобы отправить: {name}",
    ),
    (
        "Drop it on a name to send it",
        "Отпустите файл на имени, чтобы отправить",
    ),
    (
        "Drop it on a name to send it, or beside to keep it here",
        "Отпустите на имени, чтобы отправить, или рядом, чтобы оставить здесь",
    ),
    ("More\u{2026}", "Ещё\u{2026}"),
    (
        "Full \u{b7} remove a file first",
        "Полка заполнена \u{b7} сначала уберите файл",
    ),
    (
        "Full \u{b7} remove a file to add another",
        "Мест нет \u{b7} уберите лишний файл",
    ),
    (
        "Added \u{b7} click to copy, or drag it into any app",
        "Добавлено \u{b7} щелчок \u{2014} копия, или тащите",
    ),
    ("No one to send it to now", "Сейчас отправить некому"),
    (
        "Offered to {name}: waiting for a yes",
        "Предложено: {name}. Ждём согласия",
    ),
    ("Not sent to {name}", "Не отправлено: {name}"),
    ("Six files at a time", "Не больше шести файлов за раз"),
    (
        "A folder can\u{2019}t be sent: zip it first",
        "Папку отправить нельзя: сначала сожмите её в ZIP",
    ),
    (
        "A person gets files up to 25 MB",
        "Человеку можно отправить файл до 25 МБ",
    ),
    (
        "This file cannot be reached now",
        "Этот файл сейчас недоступен",
    ),
    ("The file is no longer there", "Этого файла больше нет"),
    (
        "Not there any more: try again",
        "Получатель уже недоступен. Попробуйте ещё раз",
    ),
    ("to {name}", "кому: {name}"),
    ("Receiving\u{2026}", "Получаю\u{2026}"),
    ("Take back", "Отозвать"),
    ("Download", "Скачать"),
    (
        "This file can run a program",
        "Этот файл может запустить программу",
    ),
    ("Accept", "Принять"),
    ("Block sender", "Заблокировать"),
    (
        "\u{201C}{file}\u{201D} from {name} may harm this computer when opened. Accept it only if you expected it.",
        "«{file}» (отправитель: {name}) может навредить компьютеру, если его открыть. Принимайте, только если ждали его.",
    ),
    (
        "Everything {name} has offered is declined, and they cannot offer you files until you allow it again.",
        "Все файлы, которые предлагает {name}, будут отклонены, а новые не придут, пока вы снова не разрешите.",
    ),
    ("Accept anyway", "Всё равно принять"),
    (
        "{name} wants to send you a file",
        "{name} хочет отправить вам файл",
    ),
    (
        "The file arrived damaged and was not saved. Try downloading it again.",
        "Файл пришёл повреждённым и не сохранён. Попробуйте скачать его ещё раз.",
    ),
    ("Waiting for an answer", "Ждёт ответа"),
    ("Accepted, not downloaded yet", "Принят, ещё не скачан"),
    (
        "Accepted on another of your devices",
        "Принят на другом вашем устройстве",
    ),
    ("Accepted, being downloaded", "Принят, скачивается"),
    ("Received", "Получен"),
    ("Declined", "Отклонён"),
    (
        "Taken back or no longer available",
        "Отозван или больше недоступен",
    ),
    ("Not answered in time", "Срок ожидания истёк"),
    (
        "This person does not take files from you.",
        "Этот человек не принимает от вас файлы.",
    ),
    (
        "You share no space or board with this person any more.",
        "У вас с этим человеком больше нет общего пространства или доски.",
    ),
    (
        "The file is larger than 25 MB, or the account has no room left for it.",
        "Файл больше 25 МБ, или в аккаунте не осталось для него места.",
    ),
    (
        "Too many files are waiting. Try again later.",
        "Слишком много файлов ждут ответа. Попробуйте позже.",
    ),
    (
        "This file was answered already or is no longer available.",
        "На этот файл уже ответили, или он больше недоступен.",
    ),
    (
        "The hub did not do it. Try again later.",
        "Сервер этого не сделал. Попробуйте позже.",
    ),
    ("Shelf", "Полка"),
    ("Devices", "Устройства"),
    ("Mixer", "Микшер"),
    (
        "Each app\u{2019}s own volume, as Windows\u{2019} Volume mixer has it",
        "Громкость каждого приложения, как в микшере Windows",
    ),
    ("No apps playing sound", "Ни одно приложение не играет звук"),
    ("App Usage", "Экранное время"),
    ("Timer", "Таймер"),
    ("World Clocks", "Мировые часы"),
    (
        "Under the day\u{2019}s events. Until you add a city, Windows\u{2019} own additional clocks",
        "Под событиями дня. Пока городов нет \u{2014} дополнительные часы Windows",
    ),
    ("Add a city", "Добавить город"),
    (
        "Type its name, then press Add beside it",
        "Введите название и нажмите «Добавить» рядом с городом",
    ),
    ("Kyiv, New York\u{2026}", "Киев, Нью-Йорк\u{2026}"),
    ("No such city in the list", "Такого города в списке нет"),
    (
        "Check the spelling, or take a large city with the same time",
        "Проверьте название или выберите крупный город с тем же временем",
    ),
    (
        "Type a city \u{2022} Enter adds the first one found",
        "Введите город \u{2022} Enter добавит первый найденный",
    ),
    ("Already in your list", "Уже в вашем списке"),
    ("Eight cities at most", "Не больше восьми городов"),
    (
        "Remove one to add another",
        "Уберите один, чтобы добавить другой",
    ),
    ("Show them in the island", "Показывать в острове"),
    (
        "The first three beside the time, while the island is at the top or bottom",
        "Первые три рядом со временем, если остров сверху или снизу",
    ),
    ("The same time as here", "Время как здесь"),
    ("Settings", "Настройки"),
    ("Ondaero Settings", "Настройки Ondaero"),
    ("Ondaero Assistant", "Ассистент Ondaero"),
    ("Ondaero Calendar", "Календарь Ondaero"),
    ("Alerts", "Оповещения"),
    ("Island pages", "Страницы острова"),
    ("Account and devices", "Аккаунт и устройства"),
    ("Look", "Внешний вид"),
    ("Behaviour", "Поведение"),
    ("Shortcuts", "Сочетания клавиш"),
    ("Updates", "Обновления"),
    ("About", "О программе"),
    ("Privacy and start", "Приватность и запуск"),
    ("Warnings", "Предупреждения"),
    ("Accounts", "Учётные записи"),
    // Common words and buttons.
    ("Add", "Добавить"),
    ("Add…", "Добавить…"),
    ("Allow", "Разрешить"),
    ("Allowed", "Разрешено"),
    ("Always", "Всегда"),
    ("Always allowed here", "Здесь всегда разрешено"),
    ("Deny", "Запретить"),
    ("Denied", "Запрещено"),
    ("Cancel", "Отмена"),
    ("Clear all", "Очистить всё"),
    ("Clear history", "Очистить историю"),
    ("Copy", "Копировать"),
    ("Copied", "Скопировано"),
    ("Copy what I typed", "Скопировать набранное"),
    ("Copy link", "Копировать ссылку"),
    ("Done", "Готово"),
    ("Done.", "Готово."),
    ("All done", "Всё готово"),
    ("Dismiss", "Закрыть"),
    ("Duplicate", "Дублировать"),
    ("Extend", "Расширить"),
    ("Enable", "Включить"),
    ("Turn on", "Включить"),
    ("On", "Вкл"),
    ("Off", "Выкл"),
    ("Open", "Открыть"),
    ("Open now", "Открыть сейчас"),
    ("Open Ondaero", "Открыть Ondaero"),
    ("Open Settings", "Открыть настройки"),
    ("Open GitHub", "Открыть GitHub"),
    ("Open terminal", "Открыть терминал"),
    ("Open the assistant", "Открыть ассистента"),
    ("Open to-dos", "Открытые задачи"),
    ("Quit Ondaero", "Выйти из Ondaero"),
    ("Remove", "Удалить"),
    ("Reset", "Сбросить"),
    ("Reset order", "Сбросить порядок"),
    ("Reset all settings", "Сбросить все настройки"),
    ("Save settings to a file", "Сохранить настройки в файл"),
    (
        "To take to another computer; no passwords, tasks or clipboard",
        "Чтобы перенести на другой компьютер. Без паролей и задач",
    ),
    (
        "Saved. On the other computer, load it here, in About",
        "Сохранено. На другом компьютере загрузите его здесь же",
    ),
    (
        "The file couldn\u{2019}t be written. Choose another folder",
        "Файл не записался. Выберите другую папку",
    ),
    ("Load settings from a file", "Загрузить настройки из файла"),
    (
        "The ones here are replaced; your data stays",
        "Заменят настройки на этом компьютере; данные останутся",
    ),
    (
        "Loaded: Ondaero is set as in the file",
        "Загружено: всё настроено, как в файле",
    ),
    (
        "Not a file of Ondaero\u{2019}s settings. Nothing was changed",
        "Это не файл настроек Ondaero. Ничего не изменилось",
    ),
    (
        "Load settings from a file?",
        "Загрузить настройки из файла?",
    ),
    (
        "The ones here are replaced. To be able to go back, save them to a file first",
        "Настройки здесь заменятся. Чтобы можно было вернуться, сначала сохраните их в файл",
    ),
    ("Choose file\u{2026}", "Выбрать файл\u{2026}"),
    ("Ondaero settings", "Настройки Ondaero"),
    ("Save\u{2026}", "Сохранить\u{2026}"),
    ("Load\u{2026}", "Загрузить\u{2026}"),
    ("Reset every setting?", "Сбросить все настройки?"),
    ("Resume", "Продолжить"),
    ("Pause", "Пауза"),
    ("Run", "Выполнить"),
    ("Running", "Выполняется"),
    ("Save changes", "Сохранить"),
    ("Search", "Поиск"),
    ("Show", "Показать"),
    ("Hide", "Скрыть"),
    ("Start", "Старт"),
    ("Stop", "Стоп"),
    ("Stopped", "Остановлено"),
    ("Stopped.", "Остановлено."),
    ("Still working", "Ещё работаю"),
    ("Finished", "Завершено"),
    ("Failed", "Ошибка"),
    ("Error", "Ошибка"),
    ("Something went wrong", "Что-то пошло не так"),
    ("Try again", "Попробовать снова"),
    ("Trying again in a moment", "Повтор через мгновение"),
    ("Undo", "Отменить"),
    ("Update", "Обновить"),
    ("Uninstall", "Удалить"),
    ("Install", "Установить"),
    ("Join", "Подключиться"),
    ("Go", "Перейти"),
    ("Ok", "ОК"),
    ("More", "Ещё"),
    ("None", "Нет"),
    ("Default", "По умолчанию"),
    ("Automatic", "Автоматически"),
    ("Optional", "Необязательно"),
    ("Help", "Справка"),
    ("Name", "Имя"),
    ("Title", "Название"),
    ("Description", "Описание"),
    ("Untitled", "Без названия"),
    ("Created", "Создано"),
    ("Date", "Дата"),
    ("Time", "Время"),
    ("Day", "День"),
    ("Week", "Неделя"),
    ("Weekly", "Неделя"),
    ("Seconds", "Секунды"),
    ("First", "Первый"),
    ("Second", "Второй"),
    ("Third", "Третий"),
    ("Order", "Порядок"),
    ("Size", "Размер"),
    ("Scale", "Масштаб"),
    ("Shape", "Форма"),
    ("Colour", "Цвет"),
    ("Its colour", "Его цвет"),
    ("Your own colour", "Свой цвет"),
    ("Opacity", "Прозрачность"),
    ("Layout", "Расположение"),
    ("Tabs", "Вкладки"),
    ("Keyboard shortcut", "Сочетание клавиш"),
    ("Set shortcut", "Задать сочетание"),
    ("Limit", "Лимит"),
    ("Sessions", "Сессии"),
    ("Model", "Модель"),
    ("Path", "Путь"),
    ("Links", "Ссылки"),
    ("Code", "Код"),
    ("File", "Файл"),
    ("Message", "Сообщение"),
    ("Conversation", "Разговор"),
    ("Network", "Сеть"),
    ("Display", "Экран"),
    ("Main display", "Основной экран"),
    ("All displays", "Все экраны"),
    ("Built-in Display", "Встроенный экран"),
    ("Display in use", "Экран занят"),
    ("System", "Система"),
    ("Dark", "Тёмная"),
    ("Black", "Чёрный"),
    ("Glass", "Стекло"),
    ("Glow", "Свечение"),
    ("Island", "Остров"),
    ("Notch", "Вырез"),
    ("Pill", "Капсула"),
    ("Small tab", "Маленький язычок"),
    ("Top bar", "Верхняя панель"),
    ("Window beside it", "Окно рядом"),
    ("Over windows", "Поверх окон"),
    ("Its own space", "Своё место"),
    (
        "Its own space: windows stay below the island, as below a notch",
        "Своё место: окна остаются под островом, как под вырезом",
    ),
    ("Taller Notifications page", "Высокая страница уведомлений"),
    ("Speakers", "Динамики"),
    ("Desktop", "Рабочий стол"),
    ("Documents", "Документы"),
    ("Downloads", "Загрузки"),
    ("Pictures", "Изображения"),
    ("Videos", "Видео"),
    ("Programs", "Программы"),
    ("Apps", "Приложения"),
    ("Work", "Работа"),
    ("Business", "Бизнес"),
    // Devices and power.
    ("Connected", "Подключено"),
    ("Disconnected", "Отключено"),
    ("None connected", "Ничего не подключено"),
    ("Low battery", "Низкий заряд"),
    ("No battery info", "Нет данных о заряде"),
    ("Receiver only", "Только приёмник"),
    ("Receiver can\u{2019}t be read", "Приёмник недоступен"),
    ("No devices connected", "Устройства не подключены"),
    ("Looking for devices\u{2026}", "Ищем устройства\u{2026}"),
    (
        "No devices. Bluetooth can\u{2019}t be used: this PC has none, or Windows has its service stopped",
        "Устройств нет. Bluetooth недоступен: его нет в этом ПК или его служба в Windows остановлена",
    ),
    (
        "Bluetooth is off. Turn it on above to see your devices",
        "Bluetooth выключен. Включите его выше, чтобы увидеть устройства",
    ),
    ("Connected \u{b7} Bluetooth", "Подключено \u{b7} Bluetooth"),
    ("Connected \u{b7} receiver", "Подключено \u{b7} приёмник"),
    ("Connected \u{b7} network", "Подключено \u{b7} по сети"),
    (
        "Low battery \u{b7} Bluetooth",
        "Низкий заряд \u{b7} Bluetooth",
    ),
    (
        "Low battery \u{b7} receiver",
        "Низкий заряд \u{b7} приёмник",
    ),
    ("Low battery \u{b7} network", "Низкий заряд \u{b7} по сети"),
    ("Charging \u{b7} Bluetooth", "Заряжается \u{b7} Bluetooth"),
    ("Charging \u{b7} receiver", "Заряжается \u{b7} приёмник"),
    ("Charging \u{b7} network", "Заряжается \u{b7} по сети"),
    ("Devices\u{2019} battery", "Заряд устройств"),
    ("Bluetooth device", "Bluetooth-устройство"),
    (
        "Bluetooth devices and their battery, while one is connected",
        "Bluetooth-устройства и их заряд, пока что-то подключено",
    ),
    (
        "Devices connecting, with their battery",
        "Подключение устройств и их заряд",
    ),
    ("Charging", "Заряжается"),
    ("Charger connected", "Зарядка подключена"),
    ("Charger disconnected", "Зарядка отключена"),
    ("Charging and battery", "Зарядка и батарея"),
    ("Fully charged", "Полностью заряжено"),
    ("On battery", "От батареи"),
    ("Plug in your charger soon", "Скоро подключите зарядку"),
    ("You can unplug your charger", "Можно отключить зарядку"),
    (
        "Plugged in, unplugged, full and low",
        "Подключение, отключение, полный и низкий заряд",
    ),
    ("Phone", "Телефон"),
    ("PC", "ПК"),
    ("Android phone", "Телефон Android"),
    ("Android tablet", "Планшет Android"),
    ("Windows PC", "ПК с Windows"),
    ("Linux PC", "ПК с Linux"),
    ("Offline", "Нет сети"),
    (
        "The network connection was lost",
        "Соединение с сетью потеряно",
    ),
    ("When the connection drops", "Когда пропадает соединение"),
    ("Volume", "Громкость"),
    ("Brightness", "Яркость"),
    ("Volume and brightness", "Громкость и яркость"),
    ("Volume and output", "Громкость и вывод"),
    ("Mute", "Без звука"),
    ("Muted", "Звук выключен"),
    ("Caps Lock", "Caps Lock"),
    ("No outputs", "Нет устройств вывода"),
    ("Privacy indicators", "Индикаторы приватности"),
    (
        "Dots when the camera or microphone is in use",
        "Точки, когда работает камера или микрофон",
    ),
    ("Balanced", "Сбалансированный"),
    ("High performance", "Высокая производительность"),
    ("Power saver", "Экономия энергии"),
    // Music and lyrics.
    ("Nothing playing", "Ничего не играет"),
    (
        "Play something in Spotify or on YouTube",
        "Включите что-нибудь в Spotify или на YouTube",
    ),
    ("Looking for lyrics", "Ищу текст песни"),
    ("No lyrics for this song", "Нет текста для этой песни"),
    ("Nothing to sing along to", "Нечего подпевать"),
    ("Lyrics are off", "Тексты песен выключены"),
    ("Lyrics are busy right now", "Сервис текстов сейчас занят"),
    ("Not on LRCLIB", "Нет на LRCLIB"),
    ("Instrumental", "Инструментал"),
    ("Pure music", "Только музыка"),
    ("Lyrics from NetEase too", "Тексты также из NetEase"),
    ("Show the new song", "Показывать новую песню"),
    (
        "Briefly show the new song when the track changes",
        "Ненадолго показывать новую песню при смене трека",
    ),
    (
        "Song title in the closed island",
        "Название песни в закрытом острове",
    ),
    (
        "Seekbar moves with the music",
        "Полоса прогресса движется под музыку",
    ),
    (
        "The song playing, its lyrics and its controls",
        "Играющая песня, её текст и управление",
    ),
    (
        "The played part swells with the song, while the player is open",
        "Сыгранная часть пульсирует в такт, пока плеер открыт",
    ),
    // Calls.
    ("Call", "Звонок"),
    ("Calls", "Звонки"),
    ("Calls in the island", "Звонки в острове"),
    ("Video call", "Видеозвонок"),
    ("Voice call", "Голосовой звонок"),
    (
        "See yourself and whoever you call, live in the open island",
        "Видеть себя и собеседника прямо в открытом острове",
    ),
    // Notifications.
    ("No notifications", "Нет уведомлений"),
    ("Do not disturb is on", "Режим «Не беспокоить» включён"),
    (
        "Do not disturb: new ones wait here",
        "Не беспокоить: новые ждут здесь",
    ),
    (
        "Do not disturb while focusing",
        "Не беспокоить во время фокуса",
    ),
    (
        "Turn on Do not disturb in Windows",
        "Включить «Не беспокоить» в Windows",
    ),
    (
        "Show notifications from your apps",
        "Показывать уведомления приложений",
    ),
    (
        "Show your notifications here?",
        "Показывать уведомления здесь?",
    ),
    (
        "What apps have said, newest first",
        "Что сообщили приложения, сначала новые",
    ),
    (
        "Open the island to read it",
        "Откройте остров, чтобы прочитать",
    ),
    (
        "Open the island to read them",
        "Откройте остров, чтобы прочитать",
    ),
    (
        "Open to start reading them",
        "Откройте, чтобы начать читать",
    ),
    ("Read notifications", "Читать уведомления"),
    (
        "Other apps can still show banners",
        "Другие приложения могут показывать баннеры",
    ),
    (
        "Ondaero's Notifications page is open",
        "Страница уведомлений Ondaero открыта",
    ),
    (
        "Windows is busy with its notification list",
        "Windows занята списком уведомлений",
    ),
    (
        "No alerts in the island; its Notifications page still lists them",
        "Без оповещений в острове; страница уведомлений их всё равно покажет",
    ),
    (
        "Show up to three more notifications within the top half of the display",
        "Показывать до трёх уведомлений в верхней половине экрана",
    ),
    (
        "Notifications, calls and timers show over a video or a game",
        "Уведомления, звонки и таймеры поверх видео или игры",
    ),
    (
        "Alerts over full-screen apps",
        "Оповещения поверх полноэкранных приложений",
    ),
    // Focus and timer.
    ("Ready to focus", "Готов к фокусу"),
    (
        "Ready for another focus session?",
        "Ещё одна сессия фокуса?",
    ),
    ("Start focus", "Начать фокус"),
    ("Start break", "Начать перерыв"),
    ("Break", "Перерыв"),
    ("Short break", "Короткий перерыв"),
    ("Long break", "Длинный перерыв"),
    (
        "Take a break when you\u{2019}re ready",
        "Сделайте перерыв, когда будете готовы",
    ),
    ("Break is over", "Перерыв окончен"),
    ("Focus session done", "Сессия фокуса завершена"),
    ("Focus sessions and breaks", "Сессии фокуса и перерывы"),
    ("Auto-start breaks", "Автостарт перерывов"),
    ("Auto-start focus", "Автостарт фокуса"),
    ("Sounds", "Звуки"),
    (
        "Chime when a focus session or break ends, and for reminders",
        "Звук в конце фокуса или перерыва и для напоминаний",
    ),
    // Reminders and calendar.
    ("No reminders", "Нет задач"),
    ("New reminder", "Новая задача"),
    ("Reminder", "Напоминание"),
    ("more missed: {n}", "ещё пропущено: {n}"),
    (
        "This computer reminds you, while Ondaero is running.",
        "Напомнит этот компьютер, пока Ondaero запущен.",
    ),
    ("Add to Reminders", "Добавить в напоминания"),
    ("Added to Reminders", "Добавлено в напоминания"),
    ("A list of things to do", "Список дел"),
    ("No events", "Нет событий"),
    ("New event", "Новое событие"),
    ("Nothing timed today", "Сегодня ничего по времени"),
    ("Starts", "Начало"),
    ("Ends", "Конец"),
    ("End", "Конец"),
    ("Calendar events", "События календаря"),
    ("Calendar and Timer", "Календарь и таймер"),
    ("Give the event a title", "Дайте событию название"),
    ("Could not save event", "Не удалось сохранить событие"),
    (
        "End time must be after start time",
        "Конец должен быть позже начала",
    ),
    ("Minutes before an event", "Минут до события"),
    ("Show world clocks", "Показывать мировые часы"),
    (
        "Add calendars in Email & accounts",
        "Добавьте календари в «Почта и учётные записи»",
    ),
    (
        "Allow calendar access in Privacy & security",
        "Разрешите доступ к календарю в «Конфиденциальность и защита»",
    ),
    (
        "Before each event with a time, with Join for a Meet, Zoom or Teams link",
        "Перед каждым событием со временем, с кнопкой «Подключиться» для Meet, Zoom или Teams",
    ),
    // Clipboard and files.
    ("Nothing copied yet", "Пока ничего не скопировано"),
    ("Pinned", "Закреплено"),
    ("Pinned items are kept", "Закреплённое сохраняется"),
    ("Copied from lately", "Недавно копировали из"),
    ("Keep clipboard history", "Хранить историю буфера"),
    ("Clipboard history is off", "История буфера выключена"),
    ("Clear clipboard history?", "Очистить историю буфера?"),
    (
        "Everything you copied goes; pinned items stay",
        "Всё скопированное удалится; закреплённое останется",
    ),
    (
        "Text, links, images and files you copy show up here",
        "Здесь появляются скопированные тексты, ссылки, картинки и файлы",
    ),
    (
        "What you copy; passwords from password managers are never kept",
        "Что вы копируете; пароли из менеджеров паролей не сохраняются",
    ),
    ("Never keep copies from", "Не сохранять копии из"),
    ("Never Keep Copies From", "Не сохранять копии из"),
    ("online", "в сети"),
    ("offline", "не в сети"),
    ("last online today", "последний раз в сети сегодня"),
    ("last online yesterday", "последний раз в сети вчера"),
    ("this computer", "этот компьютер"),
    ("member \u{2022} online", "участник \u{2022} в сети"),
    ("member \u{2022} offline", "участник \u{2022} не в сети"),
    (
        "member \u{2022} this computer",
        "участник \u{2022} этот компьютер",
    ),
    ("Earlier sign-ins", "Прежние входы"),
    ("Remove earlier sign-ins?", "Удалить прежние входы?"),
    (
        "Another device with the same name, if you have one, will have to sign in again",
        "Если у вас есть второе устройство с таким же именем, на нём придётся войти заново",
    ),
    ("Copies kept earlier", "Сохранённые раньше копии"),
    (
        "The history still has some from the programs above",
        "В истории остались копии из программ выше",
    ),
    (
        "Clear copies from these programs?",
        "Удалить копии из этих программ?",
    ),
    (
        "They go from the history for good; pinned items stay",
        "Они удалятся из истории насовсем; закреплённое останется",
    ),
    ("Password managers", "Менеджеры паролей"),
    (
        "KeePass, Bitwarden, 1Password, Proton Pass and others",
        "KeePass, Bitwarden, 1Password, Proton Pass и другие",
    ),
    ("Crypto wallets", "Криптокошельки"),
    (
        "Ledger, Trezor, Exodus, Electrum and others",
        "Ledger, Trezor, Exodus, Electrum и другие",
    ),
    ("Remote access", "Удалённый доступ"),
    (
        "Remote Desktop, AnyDesk, TeamViewer, PuTTY and others",
        "Удалённый рабочий стол, AnyDesk, TeamViewer, PuTTY и другие",
    ),
    ("Messengers", "Мессенджеры"),
    (
        "Telegram, WhatsApp, Signal, Discord and others",
        "Telegram, WhatsApp, Signal, Discord и другие",
    ),
    ("Open right now", "Сейчас открыты"),
    ("Installed programs", "Установленные программы"),
    ("Choose a file\u{2026}", "Выбрать файл\u{2026}"),
    ("Add an app", "Добавить приложение"),
    (
        "An open or installed one, or its file",
        "Открытое, установленное или по файлу",
    ),
    ("No files on the shelf", "На полке нет файлов"),
    (
        "Drop files here, then drag them into any app",
        "Перетащите файлы сюда, потом в любое приложение",
    ),
    (
        "Then drag it into any app, or click to copy it",
        "Потом перетащите в любое приложение или нажмите, чтобы скопировать",
    ),
    ("Drop to add it", "Отпустите, чтобы добавить"),
    (
        "Drop to keep it on the shelf",
        "Отпустите, чтобы оставить на полке",
    ),
    ("Release to add it", "Отпустите, чтобы добавить"),
    ("Drop", "Отпустить"),
    ("On the Shelf", "На полке"),
    ("It is no longer on the Shelf", "Больше не на полке"),
    (
        "The shelf holds six at a time",
        "На полке помещается шесть файлов",
    ),
    ("Files is full", "Файлы заполнены"),
    ("Added to Files", "Добавлено в файлы"),
    ("Opening Files first…", "Сначала открываю файлы…"),
    ("Too many files", "Слишком много файлов"),
    ("Saved to Downloads", "Сохранено в «Загрузки»"),
    (
        "Not enough space in Downloads",
        "Недостаточно места в «Загрузках»",
    ),
    (
        "Only files on this computer",
        "Только файлы с этого компьютера",
    ),
    ("File from phone", "Файл с телефона"),
    ("Scan with your phone", "Отсканируйте телефоном"),
    ("Scan the code with the camera", "Отсканируйте код камерой"),
    (
        "Same Wi-Fi as this computer, or its hotspot",
        "Та же сеть Wi-Fi, что у компьютера, или его точка доступа",
    ),
    (
        "Only share on a network you trust",
        "Делитесь только в доверенной сети",
    ),
    ("Phone sharing stopped", "Обмен с телефоном остановлен"),
    ("Couldn't start sharing", "Не удалось начать обмен"),
    (
        "Clipboard history, the files tray and sharing with a phone",
        "История буфера, лоток файлов и обмен с телефоном",
    ),
    (
        "File Explorer could not show it",
        "Проводник не смог это показать",
    ),
    // App usage.
    ("No usage yet", "Пока нет данных"),
    ("No usage read yet", "Данные ещё не прочитаны"),
    ("Most used", "Чаще всего"),
    (
        "Use an app for a minute and it shows up here",
        "Поработайте в приложении минуту, и оно появится здесь",
    ),
    (
        "Time spent in each app, kept on this computer for 30 days",
        "Время в каждом приложении, хранится на компьютере 30 дней",
    ),
    ("Clear app usage", "Очистить экранное время"),
    ("Clear app usage?", "Очистить экранное время?"),
    (
        "Forget every day recorded so far",
        "Забыть все записанные дни",
    ),
    // AI.
    ("Your AI", "Ваш ИИ"),
    ("No AI is set up", "ИИ не настроен"),
    ("Ask anything…", "Спросите что угодно…"),
    ("Thinking…", "Думаю…"),
    ("Working…", "Работаю…"),
    ("Today’s plan", "План на сегодня"),
    (
        "What’s on my calendar today?",
        "Что у меня сегодня в календаре?",
    ),
    ("Install an app…", "Установить приложение…"),
    ("Install ", "Установи "),
    ("Find a file…", "Найти файл…"),
    ("Find ", "Найди "),
    ("Searching the web…", "Ищу в интернете…"),
    ("Searching your files…", "Ищу в ваших файлах…"),
    ("Reading the file…", "Читаю файл…"),
    ("Reading a page…", "Читаю страницу…"),
    ("Reading the system log…", "Читаю системный журнал…"),
    ("Looking in your folder…", "Смотрю вашу папку…"),
    ("Looking at your recent files…", "Смотрю недавние файлы…"),
    (
        "Looking at your browser’s profiles…",
        "Смотрю профили браузера…",
    ),
    (
        "Checking what’s using the computer…",
        "Смотрю, чем занят компьютер…",
    ),
    ("Checking what’s installed…", "Проверяю, что установлено…"),
    ("Checking the network…", "Проверяю сеть…"),
    ("Checking this computer…", "Проверяю компьютер…"),
    (
        "Try again, or ask for less at once.",
        "Попробуйте снова или спросите покороче.",
    ),
    (
        "Install it, or pick another in Settings.",
        "Установите его или выберите другой в настройках.",
    ),
    (
        "Install Claude Code, Codex or Antigravity (agy) and sign in, then pick it in Settings.",
        "Установите Claude Code, Codex или Antigravity (agy), войдите и выберите его в настройках.",
    ),
    ("Ask again.", "Спросите снова."),
    ("Asked to run it", "Просит выполнить"),
    ("Ondaero wants to run this", "Ondaero хочет выполнить это"),
    (
        "Ondaero asks you first",
        "Ondaero спрашивает, прежде чем сделать",
    ),
    ("Delete a subtask?", "Удалить подзадачу?"),
    ("Delete an event?", "Удалить событие?"),
    ("Delete a reminder?", "Удалить напоминание?"),
    ("Invite as an editor?", "Пригласить с правом изменять?"),
    ("Invite as a viewer?", "Пригласить только для просмотра?"),
    ("Start this e-mail?", "Начать это письмо?"),
    ("Contact this address?", "Обратиться к этому адресу?"),
    (
        "Answer it from here when it asks",
        "Отвечайте отсюда, когда он спрашивает",
    ),
    (
        "Allow, deny or always allow, and when it is done",
        "Разрешить, запретить или всегда разрешать, и когда готово",
    ),
    ("Clear the conversation?", "Очистить разговор?"),
    ("Clear the conversation now", "Очистить разговор сейчас"),
    ("There is no conversation to clear", "Нечего очищать"),
    ("Keep the conversation", "Сохранять разговор"),
    ("Started a new chat", "Начат новый чат"),
    (
        "The assistant stopped on an error",
        "Ассистент остановился из-за ошибки",
    ),
    (
        "Looking through your apps…",
        "Просматриваю ваши приложения…",
    ),
    ("Use selected text", "Использовать выделенный текст"),
    ("How the assistant looks", "Как выглядит ассистент"),
    (
        "Opens the assistant. There Ctrl+C stops it, Esc closes it",
        "Открывает ассистента. Ctrl+C останавливает, Esc закрывает",
    ),
    (
        "Another app has these keys. Click them to choose others",
        "Занято другим приложением. Нажмите, чтобы выбрать другие",
    ),
    (
        "Which AI answers, signed in as you",
        "Какой ИИ отвечает от вашего имени",
    ),
    ("Three AIs work with Ondaero", "С Ondaero работают три ИИ"),
    ("About the AI", "Об ИИ"),
    ("About the AIs", "Об ИИ"),
    ("AI to answer", "ИИ для ответов"),
    ("No limits reported yet", "Лимиты ещё не получены"),
    ("Show AI usage", "Показывать лимиты ИИ"),
    ("Several plans", "Несколько тарифов"),
    ("One at a time", "По одному"),
    ("Warn at", "Предупреждать при"),
    ("Warn again at", "Повторно предупреждать при"),
    ("Sign in", "Войти"),
    (
        "Offline; showing the last numbers",
        "Нет сети; показаны последние данные",
    ),
    (
        "Offline; open this page again in a few minutes",
        "Нет сети; откройте страницу через несколько минут",
    ),
    ("Your own subscription", "Ваша подписка"),
    ("Weekly Opus limit", "Недельный лимит Opus"),
    ("Weekly Opus", "Opus за неделю"),
    ("Not checked yet", "Ещё не проверено"),
    ("Not found", "Не найдено"),
    ("Nothing found", "Ничего не найдено"),
    (
        "Try other words or another filter",
        "Попробуйте другие слова или фильтр",
    ),
    ("Check now", "Проверить сейчас"),
    ("Look for new versions", "Искать новые версии"),
    (
        "Update in a click; your things stay",
        "Обновление в один клик; ваши данные останутся",
    ),
    (
        "Ondaero asks GitHub once a day",
        "Ondaero проверяет GitHub раз в день",
    ),
    ("Asking GitHub", "Спрашиваю GitHub"),
    (
        "Downloading and installing; Settings can be closed",
        "Скачивание и установка; настройки можно закрыть",
    ),
    // Settings.
    ("Start with Windows", "Запускать вместе с Windows"),
    ("Shortcut on the desktop", "Ярлык на рабочем столе"),
    ("Opens Tasks", "Открывает задачи"),
    ("Zoom", "Масштаб"),
    (
        "Of this window; also Ctrl + and Ctrl \u{2212}",
        "Текст и кнопки в этом окне; ещё Ctrl + и Ctrl \u{2212}",
    ),
    (
        "This note was changed on another device too. Both versions are kept: remove what is not needed.",
        "Эту заметку изменили и на другом устройстве. Сохранены обе версии: уберите лишнее.",
    ),
    (
        "The shortcut could not be put on the desktop",
        "Не удалось положить ярлык на рабочий стол",
    ),
    (
        "The shortcut could not be taken off the desktop",
        "Не удалось убрать ярлык с рабочего стола",
    ),
    ("Open on hover", "Открывать при наведении"),
    ("Hover delay", "Задержка наведения"),
    (
        "How long the pointer rests before the island opens",
        "Сколько ждать указатель, прежде чем остров откроется",
    ),
    ("Hide after", "Скрывать через"),
    (
        "How long the closed island waits with the pointer away",
        "Сколько закрытый остров ждёт без указателя",
    ),
    ("Auto-hide", "Автоскрытие"),
    (
        "Hide the closed island; point at its place to bring it back",
        "Скрывать закрытый остров; наведите на его место, чтобы вернуть",
    ),
    (
        "Leave a small tab at the edge when the island hides",
        "Оставлять маленький язычок у края, когда остров скрыт",
    ),
    ("Hide in full screen", "Скрывать в полноэкранном режиме"),
    ("Reveal in full screen", "Показывать в полноэкранном режиме"),
    (
        "Out of the way of games, videos and anything full screen",
        "Не мешать играм, видео и всему полноэкранному",
    ),
    (
        "Push the pointer against the island\u{2019}s edge over a full-screen app to show it",
        "Прижмите указатель к краю, где остров, чтобы показать его поверх полноэкранного приложения",
    ),
    ("Switch tabs on hover", "Переключать вкладки при наведении"),
    (
        "Rest the pointer on a tab to turn to its page",
        "Задержите указатель на вкладке, чтобы открыть её",
    ),
    (
        "Rest the pointer on the island to open it; a click always does",
        "Задержите указатель на острове, чтобы открыть; клик открывает всегда",
    ),
    ("Icon-only tabs", "Вкладки только значками"),
    (
        "Tabs show their icons only, for a clean, simple island",
        "Вкладки показывают только значки, остров проще и чище",
    ),
    (
        "Pick fewer for a cleaner island",
        "Выберите меньше для более чистого острова",
    ),
    ("What Home shows", "Что показывает главная"),
    (
        "The cards you pick under Home below; the island opens on it",
        "Карточки, выбранные ниже; остров открывается на ней",
    ),
    ("Clock in the island", "Часы в острове"),
    ("Clock", "Часы"),
    ("Show the date", "Показывать дату"),
    ("Show AM/PM", "Показывать AM/PM"),
    ("Whether the clock shows seconds", "Показывать ли секунды"),
    ("Time format", "Формат времени"),
    ("As system", "Как в Windows"),
    ("Beside a 12-hour clock", "Рядом с 12-часовыми часами"),
    (
        "Hide Ondaero from screen captures",
        "Скрывать Ondaero при захвате экрана",
    ),
    (
        "Left out of screenshots, recordings and shared screens",
        "Не попадает на скриншоты, записи и демонстрацию экрана",
    ),
    ("Capture button", "Кнопка снимка экрана"),
    (
        "A button in the open island to take a screenshot",
        "Кнопка в открытом острове для снимка экрана",
    ),
    (
        "Follow Windows' mode for apps",
        "Как режим приложений Windows",
    ),
    (
        "Black, or glass that shows what is behind it, blurred",
        "Чёрный или стекло с размытым фоном",
    ),
    ("See-through glass", "Прозрачное стекло"),
    (
        "From clear glass to dark smoked glass",
        "От прозрачного до тёмного дымчатого стекла",
    ),
    (
        "Joined to the top of the screen, or floating free",
        "Прикреплён к верху экрана или парит",
    ),
    ("Only as tall as needed", "Высота по содержимому"),
    (
        "Grows only with the notifications there; off, always at its tallest",
        "Растёт только с уведомлениями; выкл — всегда максимальной высоты",
    ),
    ("Split pills", "Раздельные капсулы"),
    (
        "Show each activity in its own pill, up to three",
        "Каждое событие в своей капсуле, до трёх",
    ),
    (
        "With more than one display, where the island is",
        "Где остров, если экранов несколько",
    ),
    ("Windows and the island", "Окна и остров"),
    (
        "The island blends into the bar",
        "Остров сливается с панелью",
    ),
    ("Live preview", "Живой предпросмотр"),
    (
        "Ondaero waits in the notification area, bottom right",
        "Ondaero ждёт в области уведомлений справа внизу",
    ),
    ("Report a problem", "Сообщить о проблеме"),
    ("Copy a bug report", "Скопировать отчёт об ошибке"),
    (
        "Versions, displays, settings, recent errors; nothing personal",
        "Версии, экраны, настройки, недавние ошибки; ничего личного",
    ),
    ("Source code on GitHub", "Исходный код на GitHub"),
    (
        "Free and open source, under the GNU General Public License",
        "Свободная программа с открытым кодом под лицензией GNU GPL",
    ),
    (
        "Back to how Ondaero came; your data stays",
        "Вернуть Ondaero как было; ваши данные останутся",
    ),
    (
        "Your reminders, events and settings stay",
        "Напоминания, события и настройки останутся",
    ),
    ("What leaves this computer", "Что уходит с компьютера"),
    (
        "Windows asks for your permission",
        "Windows запрашивает разрешение",
    ),
    ("Settings opened there", "Там открыты настройки"),
    (
        "Windows could not open Settings",
        "Windows не смогла открыть настройки",
    ),
    ("Windows could not open it", "Windows не смогла это открыть"),
    ("Not Found", "Не найдено"),
    ("Until midnight", "До полуночи"),
    ("Mobile", "Мобильный"),
    (
        "Off until Ondaero finds an AI: install one of the three below",
        "Выключено, пока Ondaero не найдёт ИИ: установите один из трёх ниже",
    ),
    (
        "Install Claude Code, Codex or Antigravity (agy), and sign in",
        "Установите Claude Code, Codex или Antigravity (agy) и войдите",
    ),
    (
        "Claude Code, Codex (ChatGPT) and Antigravity. Install one, sign in, and Ondaero finds it",
        "Claude Code, Codex (ChatGPT) и Antigravity. Установите один, войдите, и Ondaero его найдёт",
    ),
    (
        "Installed on this PC. Not signed in yet? Run claude in a terminal",
        "Установлен на этом ПК. Не вошли? Запустите claude в терминале",
    ),
    (
        "Installed on this PC. Not signed in yet? Run codex login in a terminal",
        "Установлен на этом ПК. Не вошли? Запустите codex login в терминале",
    ),
    ("None installed", "Ничего не установлено"),
    ("Signed in with Claude Code", "Вход через Claude Code"),
    ("Signed in with Codex", "Вход через Codex"),
    ("Wi-Fi: on", "Wi-Fi: вкл"),
    ("Wi-Fi: off", "Wi-Fi: выкл"),
    ("Wi-Fi: none", "Wi-Fi: нет"),
    ("Bluetooth: on", "Bluetooth: вкл"),
    ("Bluetooth: off", "Bluetooth: выкл"),
    ("Bluetooth: none", "Bluetooth: нет"),
    // The language switch ("System" is the Alerts group's word too).
    (
        "System follows Windows\u{2019} display language",
        "«Система» \u{2014} язык интерфейса Windows",
    ),
    // The tray's menu.
    ("Settings\u{2026}", "Настройки\u{2026}"),
    (
        "Send the clipboard to the phone",
        "Отправить буфер обмена на телефон",
    ),
    // Lines that were written in Russian alone.
    ("System sounds", "Системные звуки"),
    ("Sound", "Звук"),
    ("Reply", "Ответить"),
    ("Unknown number", "Неизвестный номер"),
    ("missed call", "пропущенный звонок"),
    ("call", "звонок"),
    ("Answer", "Принять"),
    ("Silence", "Без звука"),
    ("Decline", "Отклонить"),
    ("another device", "другого устройства"),
    ("Link sent to the phone", "Ссылка отправлена на телефон"),
    ("Text sent to the phone", "Текст отправлен на телефон"),
    ("on", "на"),
    ("on another device", "на другом устройстве"),
    ("On the clipboard: text from", "В буфере обмена текст от"),
    ("Left for today:", "Осталось на сегодня:"),
    // The Devices page and its questions.
    ("Your hub", "Ваш сервер"),
    (
        "Connected \u{2022} you can add and remove devices",
        "Подключено \u{2022} можно добавлять и удалять устройства",
    ),
    (
        "Connected \u{2022} as a guest device",
        "Подключено \u{2022} как гостевое устройство",
    ),
    (
        "Not reached right now \u{2022} trying again",
        "Сейчас недоступен \u{2022} пробую снова",
    ),
    ("Add a device", "Добавить устройство"),
    ("A new code replaces this one", "Новый код заменит этот"),
    (
        "Shows a code to scan or type on the new device",
        "Покажет код, который нужно отсканировать или ввести на новом устройстве",
    ),
    ("New code", "Новый код"),
    ("Show code", "Показать код"),
    (
        "Valid 10 minutes, for one device; you confirm it here",
        "Действует 10 минут для одного устройства; подтверждение — здесь",
    ),
    ("Or scan it", "Или отсканируйте его"),
    (
        "With the Ondaero app on the phone",
        "Приложением Ondaero на телефоне",
    ),
    ("Remove\u{2026}", "Удалить\u{2026}"),
    ("Leave this hub", "Покинуть этот сервер"),
    (
        "This computer stops syncing; join again with a new code",
        "Компьютер перестанет синхронизироваться; вернуться можно с новым кодом",
    ),
    ("Leave\u{2026}", "Покинуть\u{2026}"),
    ("Leave this hub?", "Покинуть этот сервер?"),
    (
        "This computer stops syncing with your other devices",
        "Компьютер перестанет синхронизироваться с другими вашими устройствами",
    ),
    ("Remove this device?", "Удалить это устройство?"),
    (
        "It stops syncing at once; to come back it needs a new code",
        "Синхронизация прекратится сразу; чтобы вернуться, нужен новый код",
    ),
    ("Tablet", "Планшет"),
    ("Device", "Устройство"),
    ("A device", "Устройство"),
    ("Invite code", "Код приглашения"),
    ("Joined", "Подключено"),
    ("Joining\u{2026}", "Подключаюсь\u{2026}"),
    (
        "Looks for the hub on this network",
        "Ищет сервер в этой сети",
    ),
    ("Looking for the hub\u{2026}", "Ищу сервер\u{2026}"),
    (
        "Type the 12-letter code first",
        "Сначала введите 12-буквенный код",
    ),
    (
        "No Ondaero Hub answered on this network",
        "В этой сети не ответил ни один Ondaero Hub",
    ),
    (
        "The hub did not answer at that address",
        "Сервер не ответил по этому адресу",
    ),
    (
        "That code is wrong or has expired",
        "Код неверный или устарел",
    ),
    (
        "Too many wrong codes: wait a few minutes",
        "Слишком много неверных кодов: подождите несколько минут",
    ),
    ("The other device said no", "Другое устройство отказало"),
    ("Nobody answered in time", "Никто не ответил вовремя"),
    ("Ondaero: a new device", "Ondaero: новое устройство"),
    // Settings' other lines.
    (
        "Read with agy when the Usage page opens, at most every 30 minutes",
        "Читается через agy при открытии страницы «Лимиты», не чаще раза в 30 минут",
    ),
    ("Automatic (Claude Code)", "Авто: Claude Code"),
    ("Automatic (Codex)", "Авто: Codex"),
    ("Automatic (Antigravity)", "Авто: Antigravity"),
    ("2 hours without a word", "2 часа без сообщений"),
    ("30 minutes without a word", "30 минут без сообщений"),
    ("Circle", "Круг"),
    ("Pebble", "Галька"),
    ("Squircle", "Сквиркл"),
    ("Capsule", "Капсула"),
    ("Cloud", "Облако"),
    ("Hexagon", "Шестиугольник"),
    ("Ghost", "Призрак"),
    ("Cat", "Кот"),
    ("Bunny", "Кролик"),
    ("Bull", "Бык"),
    ("Star", "Звезда"),
    ("Shield", "Щит"),
    ("Rocket", "Ракета"),
    ("Speech bubble", "Облачко реплики"),
    ("Light bulb", "Лампочка"),
    ("Brain", "Мозг"),
    ("Book", "Книга"),
    ("Mug", "Кружка"),
    ("Magnifier", "Лупа"),
    ("Controller", "Геймпад"),
    ("Witch hat", "Шляпа ведьмы"),
    ("Paint brush", "Кисть"),
    ("Sprout", "Росток"),
    ("Watering can", "Лейка"),
    (
        "Natural: each object\u{2019}s own colours",
        "Естественный: у каждого предмета свои цвета",
    ),
    ("Ink", "Чернила"),
    ("Peach", "Персик"),
    ("Coral", "Коралл"),
    ("Amber", "Янтарь"),
    ("Mint", "Мята"),
    ("Teal", "Бирюза"),
    ("Sky", "Небо"),
    ("Lavender", "Лаванда"),
    ("Rose", "Роза"),
    ("Graphite", "Графит"),
    ("Violet to cyan", "От фиолетового к голубому"),
    (
        "In PowerShell: irm https://claude.ai/install.ps1 | iex. Then run claude and sign in",
        "В PowerShell: irm https://claude.ai/install.ps1 | iex. Затем запустите claude и войдите",
    ),
    (
        "Installed on this PC. Not signed in yet? Run agy in a terminal",
        "Установлен на этом ПК. Ещё не вошли? Запустите agy в терминале",
    ),
    (
        "Get its installer at antigravity.google, then run agy and sign in with Google",
        "Скачайте установщик на antigravity.google, затем запустите agy и войдите через Google",
    ),
    (
        "Ondaero has no AI or account of its own: answers use your plan with that AI, and count toward it",
        "У Ondaero нет своего ИИ и аккаунта: ответы идут по вашему тарифу у этого ИИ и учитываются в нём",
    ),
    (
        "What you ask, and what you let it see above, goes to the AI you picked, nowhere else",
        "Ваши вопросы и то, что вы разрешили выше, уходят только выбранному ИИ",
    ),
    ("Antigravity\u{2019}s terms", "Условия Antigravity"),
    (
        "Its terms bar third-party tools; Ondaero runs only the official agy, at your own risk",
        "Его условия запрещают сторонние программы; Ondaero запускает только официальный agy, на ваш риск",
    ),
    (
        "The shortcut and the \u{2726} in the open island. Off: Ondaero never asks an AI",
        "Сочетание клавиш и \u{2726} в открытом острове. Выкл.: Ondaero не обращается к ИИ",
    ),
    (
        "Never more than a day; then it is deleted, with the AI\u{2019}s copy",
        "Не дольше суток; потом удаляется вместе с копией у ИИ",
    ),
    (
        "Deletes it here and the AI\u{2019}s copy of it",
        "Удаляет здесь и копию у ИИ",
    ),
    ("Clear\u{2026}", "Очистить\u{2026}"),
    (
        "The AI sees what you select; never from terminals or password managers",
        "ИИ видит выделенное; никогда — из терминалов и менеджеров паролей",
    ),
    (
        "Let the AI read your recent notifications when you ask about them",
        "ИИ читает недавние уведомления, когда вы о них спрашиваете",
    ),
    (
        "Its body, and the light it brings to the island",
        "Его тело и свет, который он приносит на остров",
    ),
    (
        "The light along the island\u{2019}s edge while the assistant is open",
        "Свет по краю острова, пока открыт ассистент",
    ),
    (
        "Once a day, on GitHub; Ondaero says when one is out and updates in a click",
        "Раз в день, на GitHub; Ondaero сообщит о новой версии и обновится в один клик",
    ),
    (
        "Copied: paste it in a new issue on Ondaero's GitHub",
        "Скопировано: вставьте в новый issue на GitHub Ondaero",
    ),
    ("At the start only", "Только в начале"),
    ("1 minute", "1 минута"),
    ("2 minutes", "2 минуты"),
    ("5 minutes", "5 минут"),
    ("10 minutes", "10 минут"),
    ("15 minutes", "15 минут"),
    ("30 minutes", "30 минут"),
    ("1 hour", "1 час"),
    ("60 ms", "60 мс"),
    ("120 ms", "120 мс"),
    ("200 ms", "200 мс"),
    ("300 ms", "300 мс"),
    ("500 ms", "500 мс"),
    ("750 ms", "750 мс"),
    ("1 second", "1 секунда"),
    ("2 seconds", "2 секунды"),
    ("3 seconds", "3 секунды"),
    ("5 seconds", "5 секунд"),
    ("10 seconds", "10 секунд"),
    ("30 seconds", "30 секунд"),
    (
        "12- or 24-hour, wherever Ondaero shows the time",
        "12- или 24-часовой, везде, где Ondaero показывает время",
    ),
    ("24-hour", "24-часовой"),
    ("12-hour", "12-часовой"),
    (
        "Off: a plain dark island; the open island still shows the time",
        "Выкл.: простой тёмный остров; открытый остров всё равно показывает время",
    ),
    (
        "The day beside the time on the closed island, as \u{201c}Thu 26\u{201d}",
        "День рядом со временем на закрытом острове, например \u{201c}Чт 26\u{201d}",
    ),
    (
        "While music plays, the song\u{2019}s title and artist take the clock\u{2019}s place",
        "Пока играет музыка, название и исполнитель занимают место часов",
    ),
    (
        "When its alert shows, and again as it starts",
        "Когда показано оповещение, и ещё раз при начале",
    ),
    (
        "Under the day\u{2019}s events on the Calendar page; click them for more",
        "Под событиями дня на странице «Календарь»; нажмите, чтобы увидеть больше",
    ),
    (
        "Opens the island on this page; pressed again, closes it",
        "Открывает остров на этой странице; повторное нажатие закрывает",
    ),
    (
        "Its own alerts wait during focus sessions; apps can\u{2019}t turn on Windows\u{2019} own",
        "Оповещения Ondaero ждут во время фокусировки; приложения не могут включить её в Windows",
    ),
    (
        "The call\u{2019}s length, mute and a way back to it",
        "Длительность звонка, выключение микрофона и возврат к нему",
    ),
    (
        "Look up the playing song\u{2019}s lyrics on LRCLIB",
        "Искать текст играющей песни на LRCLIB",
    ),
    (
        "When LRCLIB has none; sends the song\u{2019}s title and artist to music.163.com",
        "Если на LRCLIB нет; отправляет название и исполнителя на music.163.com",
    ),
    (
        "Notifications shown by Windows, not the island",
        "Уведомления показывает Windows, а не остров",
    ),
    (
        "Read from Windows\u{2019} own notification list on this PC; nothing leaves it",
        "Читаются из списка уведомлений Windows на этом ПК; ничего не покидает его",
    ),
    (
        "Shown in the island as well: Windows\u{2019} own can\u{2019}t be hidden by apps",
        "Показывается и в острове: собственный индикатор Windows приложения скрыть не могут",
    ),
    (
        "When it turns on or off",
        "Когда включается или выключается",
    ),
    (
        "Low, at 20, 10 and 5%; the phone also once it is charged",
        "Низкий: 20, 10 и 5%. О телефоне и когда он зарядился",
    ),
    (
        "The month, the day\u{2019}s events and world clocks",
        "Месяц, события дня и мировые часы",
    ),
    (
        "Your AI plans\u{2019} limits, and warnings as one nears its end",
        "Лимиты ваших тарифов ИИ и предупреждения, когда лимит близок",
    ),
    (
        "Put the tabs back in Ondaero\u{2019}s own order",
        "Вернуть вкладкам порядок Ondaero",
    ),
    (
        "Sign in to Claude Code, Codex or Antigravity to see your plan",
        "Войдите в Claude Code, Codex или Antigravity, чтобы увидеть свой тариф",
    ),
    (
        "The Usage page and its warnings",
        "Страница «Лимиты» и её предупреждения",
    ),
    (
        "Not installed now: install Antigravity (agy) and its limits show again",
        "Сейчас не установлен: установите Antigravity (agy), и лимиты появятся снова",
    ),
    (
        "How the Usage page shows more than one plan",
        "Как страница «Лимиты» показывает несколько тарифов",
    ),
    ("All, in rows", "Все, строками"),
    ("All, side by side", "Все, рядом"),
    (
        "Its place on the Usage page",
        "Его место на странице «Лимиты»",
    ),
    (
        "An alert once a plan has used this much of its limit",
        "Оповещение, когда тариф израсходовал столько от лимита",
    ),
    (
        "A second alert, nearer the limit",
        "Второе оповещение, ближе к лимиту",
    ),
    (
        "Every app\u{2019}s time recorded so far goes; this can\u{2019}t be undone",
        "Всё записанное время приложений удалится; это нельзя отменить",
    ),
    (
        "Deleted here and from the AI\u{2019}s own history on this computer",
        "Удаляется здесь и из собственной истории ИИ на этом компьютере",
    ),
    (
        "Back to how Ondaero came, the Timer\u{2019}s lengths too; your data stays",
        "Вернуть Ondaero как было при установке, и длительности таймера тоже; ваши данные останутся",
    ),
    (
        "Type, or Ctrl+V to paste \u{2022} Enter when done",
        "Введите или вставьте Ctrl+V \u{2022} Enter, чтобы закончить",
    ),
    (
        "Press the new keys \u{2022} Esc cancels \u{2022} Backspace clears",
        "Нажмите новые клавиши \u{2022} Esc — отмена \u{2022} Backspace — очистить",
    ),
    (
        "Hold Ctrl, Alt or the Windows key with it \u{2022} Esc cancels",
        "Удерживайте с ней Ctrl, Alt или клавишу Windows \u{2022} Esc — отмена",
    ),
    (
        "Use a letter, a number, Space or F1 to F12 \u{2022} Esc cancels",
        "Буква, цифра, пробел или F1–F12 \u{2022} Esc — отмена",
    ),
    (
        "Ondaero uses this one already \u{2022} press another, Esc cancels",
        "Ondaero уже использует это сочетание \u{2022} нажмите другое, Esc — отмена",
    ),
    (
        "Another app uses this one \u{2022} press another, Esc cancels",
        "Это сочетание занято другим приложением \u{2022} нажмите другое, Esc — отмена",
    ),
    ("Press keys\u{2026}", "Нажмите клавиши\u{2026}"),
    // Tasks on this computer, without a hub.
    (
        "Your tasks are on this computer only. To sync them, connect a hub in Settings \u{2192} Account and devices.",
        "Задачи хранятся только на этом компьютере. Чтобы синхронизировать их, подключите сервер в Настройки \u{2192} Аккаунт и устройства.",
    ),
    ("This computer", "Этот компьютер"),
    ("On this device", "На этом устройстве"),
    // Onboarding, profile, approvals and person invites (onboarding-spec.md: the words table first).
    ("Set up a new hub", "Настроить новый сервер"),
    ("Join a hub", "Подключиться к серверу"),
    ("Use on this device only", "Только на этом устройстве"),
    ("Setup code", "Код настройки"),
    ("Code from another device", "Код с другого устройства"),
    ("Code by e-mail", "Код по e-mail"),
    ("Your name", "Ваше имя"),
    ("E-mail (optional)", "E-mail (необязательно)"),
    ("Hub name", "Имя сервера"),
    (
        "Workspace (optional)",
        "Рабочее пространство (необязательно)",
    ),
    ("Profile", "Профиль"),
    ("Mine", "Моё"),
    ("Someone new\u{2026}", "Новый человек\u{2026}"),
    ("Connect to a hub", "Войти или подключить свой сервер"),
    (
        "Your tasks stay on this computer until you do",
        "Пока вы не вошли, задачи хранятся только на этом компьютере",
    ),
    ("Connect\u{2026}", "Подключить\u{2026}"),
    ("Advanced", "Дополнительно"),
    ("Welcome to Ondaero", "Добро пожаловать в Ondaero"),
    (
        "Your tasks and notes on every device.",
        "Ваши задачи и заметки — на всех устройствах.",
    ),
    (
        "Everything stays here. You can connect a hub later.",
        "Всё останется здесь. Сервер можно подключить позже.",
    ),
    ("Choose", "Выбрать"),
    (
        "Sign in to a hub you or your family already use.",
        "Войдите на сервер, которым уже пользуетесь вы или ваша семья.",
    ),
    (
        "Run Ondaero Hub on a home server, a Raspberry Pi or a NAS.",
        "Запустите Ondaero Hub на домашнем сервере, Raspberry Pi или NAS.",
    ),
    ("1. Get Ondaero Hub", "1. Скачайте Ondaero Hub"),
    (
        "Its guide has the compose file for Docker",
        "В инструкции есть compose-файл для Docker",
    ),
    ("Open guide", "Открыть инструкцию"),
    ("2. Start it", "2. Запустите его"),
    ("Copy command", "Скопировать команду"),
    ("3. Note the setup code", "3. Найдите код настройки"),
    (
        "Shown in the hub\u{2019}s log: docker compose logs hub",
        "Он есть в журнале сервера: docker compose logs hub",
    ),
    ("Is it running?", "Сервер запущен?"),
    (
        "Then find it on this network",
        "Тогда найдите его в этой сети",
    ),
    ("Next", "Далее"),
    (
        "Looking for hubs on this network\u{2026}",
        "Ищу серверы в этой сети\u{2026}",
    ),
    (
        "No hub found on this network",
        "В этой сети сервер не найден",
    ),
    (
        "Check that it is running, or enter its address",
        "Проверьте, что он запущен, или введите его адрес",
    ),
    ("Search again", "Искать снова"),
    (
        "Hubs on this network answer by themselves",
        "Серверы в этой сети отвечают сами",
    ),
    ("Find your hub", "Найдите свой сервер"),
    ("Or enter it yourself", "Или введите его сами"),
    ("Hub address", "Адрес сервера"),
    (
        "For example 192.168.1.20 or https://hub.example.net",
        "Например, 192.168.1.20 или https://hub.example.net",
    ),
    ("Use this address", "Использовать этот адрес"),
    (
        "The port is 47801 unless you give another",
        "Порт 47801, если не указан другой",
    ),
    ("Or paste a link", "Или вставьте ссылку"),
    (
        "An ondaero://join link from another device",
        "Ссылка ondaero://join с другого устройства",
    ),
    ("Use this link", "Использовать ссылку"),
    (
        "Its code signs this computer in",
        "Её код подключит этот компьютер",
    ),
    ("How others see you", "Так вас увидят другие"),
    (
        "For a code when you sign in on a new device",
        "Для кода, когда вы входите на новом устройстве",
    ),
    ("Set up", "Настроить"),
    (
        "This computer becomes the hub\u{2019}s first device",
        "Этот компьютер станет первым устройством сервера",
    ),
    (
        "On a device already connected, open Devices \u{2192} Add a device.",
        "На уже подключённом устройстве откройте Устройства \u{2192} Добавить устройство.",
    ),
    (
        "A code goes to the e-mail you gave this hub",
        "Код придёт на e-mail, указанный на этом сервере",
    ),
    ("I was invited", "Меня пригласили"),
    (
        "A code from an invite e-mail or from another person",
        "Код из письма-приглашения или от другого человека",
    ),
    (
        "12 letters and digits, or paste the link",
        "12 букв и цифр, или вставьте ссылку",
    ),
    (
        "Then confirm on the other device",
        "Затем подтвердите на другом устройстве",
    ),
    (
        "An invite lets you in at once",
        "Приглашение впускает сразу",
    ),
    ("E-mail", "E-mail"),
    ("Send me a code", "Прислать мне код"),
    ("It comes in a minute or two", "Он придёт через минуту-две"),
    ("Send code", "Отправить код"),
    (
        "If this e-mail belongs to someone on this hub, a code is on its way",
        "Если этот e-mail есть на сервере, код уже в пути",
    ),
    ("Code from the e-mail", "Код из письма"),
    (
        "Sign in with your phone or e-mail.",
        "Вход с телефона или по почте.",
    ),
    (
        "Show a QR code to scan in Ondaero.",
        "Показать QR-код для сканирования в Ondaero.",
    ),
    (
        "Use a code from another device",
        "Войти кодом с другого устройства",
    ),
    ("Sign in with your phone", "Войти с помощью телефона"),
    ("Approved on your phone", "Вход подтверждён на телефоне"),
    (
        "Continue only if you scanned the code and this is your account.",
        "Продолжайте, только если вы сами отсканировали код и это ваш аккаунт.",
    ),
    ("New QR code", "Новый QR-код"),
    (
        "On your phone, open Ondaero, then Settings → Scan PC code. Scan this QR and compare the numbers.",
        "В Ondaero на телефоне откройте «Настройки» → «Сканировать код ПК». Наведите камеру на QR-код и сверьте числа.",
    ),
    (
        "Valid for 3 minutes. Keep this window open.",
        "Код действует 3 минуты. Оставьте это окно открытым.",
    ),
    ("Getting a QR code…", "Получаем QR-код…"),
    (
        "Scan the QR code in Ondaero on your phone",
        "Отсканируйте QR-код в Ondaero на телефоне",
    ),
    ("Show QR", "Показать QR"),
    (
        "I already have a code from the e-mail",
        "У меня уже есть код из письма",
    ),
    (
        "Request a fresh code 24 hours after the first approval request. You can close Ondaero while you wait.",
        "Запросите новый код через 24 часа после первой попытки входа с подтверждением. Пока ждёте, Ondaero можно закрыть.",
    ),
    (
        "These digits are for comparison only. Do not enter them in the e-mail code field.",
        "Это число нужно только для сверки. Вводить его в поле для кода из письма не нужно.",
    ),
    ("Enter the code from your e-mail", "Введите код из письма"),
    (
        "Paste with Ctrl+V or type the code and press Enter",
        "Вставьте код через Ctrl+V или введите вручную и нажмите Enter",
    ),
    ("8 letters and digits", "8 букв и цифр"),
    ("The code holds 15 minutes", "Код действует 15 минут"),
    // The Welcome screens (welcome.rs).
    // Welcome v2: three ways to start (welcome-v2-spec.md). The "Self-host" badge stays as it is.
    ("Only on this device", "Только на этом устройстве"),
    (
        "Everything stays here. You can connect later.",
        "Всё останется здесь. Подключиться можно позже.",
    ),
    (
        "Use a QR link or device code",
        "Подключить по QR-ссылке или коду",
    ),
    (
        "On a connected device, open Devices (on a computer or in a browser they are in Settings) and press Add a device. Enter the code under the QR here.",
        "На подключённом устройстве откройте «Устройства» (на компьютере и в браузере они в «Настройках») и нажмите «Добавить устройство». Введите здесь код под QR.",
    ),
    (
        "On a connected device, open Devices (on a computer or in a browser they are in Settings) and press Add a device.",
        "На подключённом устройстве откройте «Устройства» (на компьютере и в браузере они в «Настройках») и нажмите «Добавить устройство».",
    ),
    ("Ondaero account", "Аккаунт Ondaero"),
    (
        "Sign in with e-mail. Sync without your own server.",
        "Вход по e-mail. Синхронизация без своего сервера.",
    ),
    ("Soon", "Скоро"),
    ("Your own server", "Свой сервер"),
    (
        "Ondaero Hub at home, on a Raspberry Pi or NAS.",
        "Ondaero Hub дома, на Raspberry Pi или NAS.",
    ),
    (
        "Ondaero\u{2019}s cloud is being prepared. Until then, use Ondaero on this device or connect your own server \u{2014} your tasks can move to the account later.",
        "Облако Ondaero ещё готовится. А пока пользуйтесь Ondaero на этом устройстве или подключите свой сервер \u{2014} задачи можно будет перенести в аккаунт позже.",
    ),
    ("Use on this device", "Использовать на этом устройстве"),
    (
        "Ondaero Hub runs on your own computer, Raspberry Pi or NAS. Your data never leaves it.",
        "Ondaero Hub работает на вашем компьютере, Raspberry Pi или NAS. Данные не покидают его.",
    ),
    ("Connect to my server", "Подключиться к своему серверу"),
    (
        "The hub is already running at home or at work.",
        "Сервер уже работает дома или на работе.",
    ),
    ("Install a new server", "Установить новый сервер"),
    ("Restart this PC", "Перезагрузить компьютер"),
    (
        "Update Antigravity (agy) to 1.1.11 or newer",
        "Обновите Antigravity (agy) до 1.1.11 или новее",
    ),
    (
        "Update from Isle's icon in the notification area, or in Settings.",
        "Обновите через значок Ondaero в области уведомлений или в настройках.",
    ),
    ("Shut down this PC", "Выключить компьютер"),
    ("Put this PC to sleep", "Перевести компьютер в сон"),
    (
        "Update every app that has an update",
        "Обновить все приложения, у которых есть обновление",
    ),
    (
        "Step-by-step guide: Docker, Raspberry Pi or NAS.",
        "Пошаговая инструкция: Docker, Raspberry Pi или NAS.",
    ),
    (
        "An old hub configuration is in the way. Forget it in Settings \u{2192} Account and devices",
        "Мешает старая настройка сервера. Удалите её в Настройки \u{2192} Аккаунт и устройства",
    ),
    ("Get Ondaero Hub", "Скачайте Ondaero Hub"),
    ("Start it", "Запустите его"),
    ("Note the setup code", "Найдите код настройки"),
    (
        "No hub found on this network. Check that it is running, or enter its address.",
        "В этой сети сервер не найден. Проверьте, что он запущен, или введите его адрес.",
    ),
    (
        "New hub \u{2014} needs setup",
        "Новый сервер \u{2014} нужна настройка",
    ),
    ("Waiting for approval", "Ждём подтверждения"),
    ("Waiting for approval\u{2026}", "Ждём подтверждения\u{2026}"),
    (
        "On your other device, check that it shows this number, then allow it.",
        "На другом устройстве проверьте, что там это же число, и разрешите вход.",
    ),
    (
        "Moved, they go to your Tasks list on the hub. Kept, they stay in an \u{201C}On this device\u{201D} list.",
        "Перенесённые попадут в ваш список «Задачи» на сервере, оставленные \u{2014} в список «На этом устройстве».",
    ),
    ("Open Tasks", "Открыть задачи"),
    (
        "Your tasks and devices sync through it now",
        "Теперь задачи и устройства синхронизируются через него",
    ),
    (
        "Move 1 task from this device to the hub?",
        "Перенести 1 задачу с этого устройства на сервер?",
    ),
    (
        "They go to your Tasks list on the hub",
        "Они попадут в ваш список «Задачи» на сервере",
    ),
    ("Move", "Перенести"),
    ("Keep on this device", "Оставить на этом устройстве"),
    (
        "They stay in an \u{201C}On this device\u{201D} list",
        "Они останутся в списке «На этом устройстве»",
    ),
    ("Keep", "Оставить"),
    ("All set", "Всё готово"),
    (
        "See your devices and profile",
        "Смотрите свои устройства и профиль",
    ),
    ("Back", "Назад"),
    (
        "Allow it only if the number on it is the same",
        "Разрешайте, только если число на нём совпадает",
    ),
    ("Whose device is it?", "Чьё это устройство?"),
    (
        "It sees only that person\u{2019}s tasks and lists",
        "Оно увидит только задачи и списки этого человека",
    ),
    ("Their name", "Имя"),
    (
        "A new person, with tasks of their own",
        "Новый человек со своими задачами",
    ),
    ("unknown system", "неизвестная система"),
    ("Just now", "Только что"),
    ("Save profile", "Сохранить профиль"),
    ("Sign out of this hub", "Выйти с этого сервера"),
    (
        "Your tasks stay on the hub; this computer stops syncing them",
        "Задачи останутся на сервере; этот компьютер перестанет их синхронизировать",
    ),
    ("Sign out\u{2026}", "Выйти\u{2026}"),
    ("Sign out of this hub?", "Выйти с этого сервера?"),
    (
        "Your tasks stay on the hub. This computer stops syncing and keeps only its own",
        "Задачи останутся на сервере. Этот компьютер перестанет синхронизироваться и сохранит только свои",
    ),
    ("Sign out", "Выйти"),
    ("Invite a person", "Пригласить человека"),
    (
        "Their code \u{2022} valid 7 days, for one person",
        "Код приглашения \u{2022} 7 дней, для одного человека",
    ),
    ("Or they scan it", "Или пусть отсканируют"),
    (
        "With the Ondaero app on their phone",
        "Приложением Ondaero на их телефоне",
    ),
    ("Link", "Ссылка"),
    ("Invite someone else", "Пригласить ещё кого-то"),
    ("New invite", "Новое приглашение"),
    (
        "They get tasks of their own and sign in with a code",
        "У человека будут свои задачи, а войдёт он по коду",
    ),
    ("Invite\u{2026}", "Пригласить\u{2026}"),
    (
        "The hub sends them the code, if it sends mail",
        "Сервер пришлёт код письмом, если почта настроена",
    ),
    ("They can edit its tasks", "Сможет изменять его задачи"),
    ("Create invite", "Создать приглашение"),
    (
        "Valid 7 days, for one person",
        "7 дней, для одного человека",
    ),
    (
        "The hub did not answer. Check the address and try again",
        "Сервер не ответил. Проверьте адрес и попробуйте снова",
    ),
    (
        "That code is wrong or has expired. Get a new one",
        "Код неверный или истёк. Получите новый",
    ),
    (
        "Nobody answered in time. Try again with a new code",
        "Никто не ответил вовремя. Попробуйте с новым кодом",
    ),
    (
        "This hub is already set up \u{2014} sign in instead",
        "Этот сервер уже настроен \u{2014} войдите на него",
    ),
    (
        "This hub can\u{2019}t send codes by e-mail. Use a code from another device",
        "Этот сервер не отправляет коды по e-mail. Возьмите код с другого устройства",
    ),
    (
        "Someone on this hub already has this e-mail",
        "Этот e-mail уже есть у кого-то на сервере",
    ),
    (
        "Check your name, e-mail and the hub name",
        "Проверьте имя, e-mail и имя сервера",
    ),
    (
        "Copied: paste it on the server",
        "Скопировано: вставьте на сервере",
    ),
    (
        "That is not an ondaero://join link. Copy it again",
        "Это не ссылка ondaero://join. Скопируйте её снова",
    ),
    (
        "Type the 8 letters and digits from the e-mail",
        "Введите 8 букв и цифр из письма",
    ),
    ("Link copied", "Ссылка скопирована"),
    ("Looking at that address\u{2026}", "Проверяю адрес\u{2026}"),
    (
        "Type the 12 letters and digits of the code",
        "Введите 12 букв и цифр кода",
    ),
    ("Choose a hub first", "Сначала выберите сервер"),
    ("Signing in\u{2026}", "Вхожу\u{2026}"),
    (
        "Type the 12 letters and digits of the setup code",
        "Введите 12 букв и цифр кода настройки",
    ),
    (
        "Type your name, up to 40 letters",
        "Введите имя, до 40 букв",
    ),
    (
        "Check the e-mail, or leave it empty",
        "Проверьте e-mail или оставьте поле пустым",
    ),
    (
        "The hub name is up to 40 letters",
        "Имя сервера — до 40 букв",
    ),
    ("Setting up\u{2026}", "Настраиваю\u{2026}"),
    ("Check the e-mail", "Проверьте e-mail"),
    ("Saving\u{2026}", "Сохраняю\u{2026}"),
    (
        "Type their name, up to 40 letters",
        "Введите имя человека, до 40 букв",
    ),
    ("Creating\u{2026}", "Создаю\u{2026}"),
    ("Type their name first", "Сначала введите имя"),
    ("Saved", "Сохранено"),
    ("Check the name and e-mail", "Проверьте имя и e-mail"),
    (
        "The hub could not save it. Try again",
        "Сервер не смог сохранить. Попробуйте снова",
    ),
    (
        "Your account has as many devices as it may. Remove one below, then allow it",
        "В аккаунте уже столько устройств, сколько можно. Удалите одно ниже и разрешите снова",
    ),
    (
        "That person is not on the hub any more",
        "Этого человека больше нет на сервере",
    ),
    (
        "Only the hub\u{2019}s owners can let devices in",
        "Впускать устройства могут только владельцы сервера",
    ),
    (
        "The hub did not answer. Try again",
        "Сервер не ответил. Попробуйте снова",
    ),
    (
        "Only the hub\u{2019}s owners invite people",
        "Приглашать людей могут только владельцы сервера",
    ),
    (
        "The hub did not make the invite. Try again",
        "Сервер не создал приглашение. Попробуйте снова",
    ),
    // An Ondaero account (a cloud hub): signing in by e-mail, waiting for another device, the Devices page.
    ("Sending\u{2026}", "Отправляю\u{2026}"),
    (
        "Type the e-mail of your account: a code goes to it. You don\u{2019}t need a password.",
        "Введите e-mail вашего аккаунта: на него придёт код. Пароль не нужен.",
    ),
    (
        "Type your e-mail: a code goes to it. You don\u{2019}t need a password.",
        "Введите ваш e-mail: на него придёт код. Пароль не нужен.",
    ),
    ("Create an Ondaero account", "Новый аккаунт Ondaero"),
    ("Create account", "Создать аккаунт"),
    ("I have an account", "У меня есть аккаунт"),
    (
        "You will sign in with this address",
        "Вы будете входить с этим адресом",
    ),
    (
        "By creating an account you accept the terms of use and the privacy policy:",
        "Создавая аккаунт, вы принимаете условия использования и политику конфиденциальности:",
    ),
    ("Terms of use", "Условия использования"),
    ("Privacy policy", "Политика конфиденциальности"),
    (
        "No Ondaero account has this e-mail. Check the address or create an account",
        "Аккаунта с этим e-mail нет. Проверьте адрес или создайте аккаунт",
    ),
    (
        "This e-mail already has an account. Sign in to it",
        "С этим e-mail аккаунт уже есть. Войдите в него",
    ),
    (
        "Create one or sign in: with your e-mail or phone.",
        "Создать или войти: по e-mail или через телефон.",
    ),
    ("Your account is this address", "Ваш аккаунт — этот адрес"),
    (
        "A new code lets this device in without your other devices. They and your mailbox are told.",
        "Новый код впустит это устройство без ваших других устройств. Им и на почту придёт уведомление.",
    ),
    (
        "This code lets this device in without your other devices. They and your mailbox are told.",
        "Этот код впустит это устройство без ваших других устройств. Им и на почту придёт уведомление.",
    ),
    (
        "A code is on its way. It works for 10 minutes.",
        "Код уже в пути. Он действует 10 минут.",
    ),
    (
        "No code? Registration opens soon: for now only existing accounts sign in.",
        "Нет кода? Регистрация скоро откроется: пока входят только существующие аккаунты.",
    ),
    ("6 digits", "6 цифр"),
    ("Send a new code", "Отправить новый код"),
    (
        "On a device already signed in to your account, open Ondaero: check that it shows this number, then allow it.",
        "На устройстве, где уже выполнен вход в аккаунт, откройте Ondaero: проверьте, что там это же число, и разрешите вход.",
    ),
    (
        "Can\u{2019}t reach your other devices? Sign in with a new code",
        "Нет доступа к другим устройствам? Войдите с новым кодом",
    ),
    (
        "Type the 6 digits from the e-mail",
        "Введите 6 цифр из письма",
    ),
    (
        "Move 1 task from this device to your account?",
        "Перенести 1 задачу с этого устройства в аккаунт?",
    ),
    (
        "Moved, they go to your Tasks list in your account. Kept, they stay in an \u{201C}On this device\u{201D} list.",
        "Перенесённые попадут в список «Задачи» в аккаунте. Оставленные будут в списке «На этом устройстве».",
    ),
    (
        "They go to your Tasks list in your account",
        "Они попадут в список «Задачи» в аккаунте",
    ),
    (
        "Connected to your Ondaero account",
        "Подключено к аккаунту Ondaero",
    ),
    (
        "Signed in to your Ondaero account.",
        "Вход в аккаунт Ondaero выполнен.",
    ),
    ("Sign out of this device", "Выйти на этом устройстве"),
    ("Sign out of this device?", "Выйти на этом устройстве?"),
    // An Ondaero account's e-mail and deleting it (account.rs)
    (
        "You sign in with it; a new one is confirmed with a code",
        "С ним вы входите; новый подтверждается кодом",
    ),
    (
        "Sent to the new address, valid 10 minutes",
        "Отправлен на новый адрес, действует 10 минут",
    ),
    ("Use the new e-mail", "Сменить e-mail"),
    ("Confirm", "Подтвердить"),
    ("Your e-mail is changed", "E-mail изменён"),
    ("Delete account", "Удалить аккаунт"),
    ("API keys", "API-ключи"),
    ("Work through the API", "Работа через API"),
    ("Connected assistants", "Подключённые ассистенты"),
    (
        "What each may see and change, and whether it asks you first: on ondaero.com",
        "Что каждый может видеть и менять и спрашивает ли вас сначала: на ondaero.com",
    ),
    ("A copy of your data", "Копия ваших данных"),
    (
        "Lists, tasks, comments and files in one archive, from your account on ondaero.com",
        "Списки, задачи, комментарии и файлы одним архивом, в вашем аккаунте на ondaero.com",
    ),
    ("Open the site", "Открыть сайт"),
    (
        "A key lets a script or an AI assistant work with your tasks and shared spaces",
        "Ключ даёт скрипту или ИИ-ассистенту работать с вашими задачами и общими пространствами",
    ),
    ("How to", "Как это сделать"),
    ("Your new key is ready", "Новый ключ готов"),
    (
        "Copy it now: it can\u{2019}t be had again later",
        "Скопируйте сейчас: потом его не получить",
    ),
    ("Copy key", "Скопировать ключ"),
    ("Key saved", "Ключ сохранён"),
    (
        "It stops working if you sign out of this device",
        "Он перестанет работать, если выйти из аккаунта на этом устройстве",
    ),
    ("New key", "Новый ключ"),
    ("What it is for", "Для чего он"),
    ("Report script", "Скрипт отчёта"),
    ("What the key may do", "Что можно ключу"),
    (
        "To ask questions, viewing is enough",
        "Чтобы задавать вопросы, хватит чтения",
    ),
    ("View and change", "Чтение и изменение"),
    ("How long it works", "Срок действия"),
    ("90 days", "90 дней"),
    ("30 days", "30 дней"),
    ("1 year", "1 год"),
    ("No end date", "Без срока"),
    ("Create key", "Создать ключ"),
    ("Your keys", "Ваши ключи"),
    ("Revoke\u{2026}", "Отозвать\u{2026}"),
    ("Revoke this key?", "Отозвать этот ключ?"),
    (
        "Everything that uses it loses access at once",
        "Всё, что им пользуется, сразу потеряет доступ",
    ),
    ("Revoke", "Отозвать"),
    ("Type what the key is for", "Напишите, для чего ключ"),
    (
        "Copied: paste it where it is needed",
        "Скопировано: вставьте туда, где он нужен",
    ),
    (
        "Couldn\u{2019}t copy the key. Try again",
        "Не удалось скопировать ключ. Попробуйте ещё раз",
    ),
    (
        "You have the most keys allowed. Revoke one first",
        "У вас уже максимум ключей. Сначала отзовите один",
    ),
    (
        "Its tasks, lists and devices; this computer keeps only its own",
        "Его задачи, списки и устройства; на этом компьютере останутся только его собственные",
    ),
    ("Delete\u{2026}", "Удалить\u{2026}"),
    ("Code to delete the account", "Код для удаления аккаунта"),
    (
        "Sent to your e-mail, valid 10 minutes",
        "Отправлен на ваш e-mail, действует 10 минут",
    ),
    ("Delete the account for good", "Удалить аккаунт навсегда"),
    ("Deleting\u{2026}", "Удаляю\u{2026}"),
    ("Delete your Ondaero account?", "Удалить аккаунт Ondaero?"),
    (
        "A code goes to your e-mail first. The account\u{2019}s tasks, lists and devices are deleted; this computer keeps only its own",
        "Сначала на ваш e-mail придёт код. Задачи, списки и устройства аккаунта будут удалены; на этом компьютере останутся только его собственные",
    ),
    ("Your Ondaero account is deleted", "Аккаунт Ondaero удалён"),
    (
        "This computer keeps only its own tasks",
        "На этом компьютере остались только его собственные задачи",
    ),
    (
        "Ondaero\u{2019}s cloud did not answer. Try again",
        "Облако Ondaero не ответило. Попробуйте снова",
    ),
    (
        "Check the e-mail: it may be someone else\u{2019}s",
        "Проверьте e-mail: возможно, он уже чей-то",
    ),
    (
        "The code could not be sent. Try again later",
        "Не удалось отправить код. Попробуйте позже",
    ),
    (
        "This account has no e-mail to send a code to",
        "У этого аккаунта нет e-mail, куда отправить код",
    ),
    (
        "Your tasks stay in your account; this computer stops syncing them",
        "Задачи останутся в аккаунте; этот компьютер перестанет их синхронизировать",
    ),
    (
        "Your tasks stay in your account. This computer stops syncing and keeps only its own",
        "Задачи останутся в аккаунте. Этот компьютер перестанет синхронизироваться и оставит только свои",
    ),
    // What went wrong signing in to an account (cloud.rs).
    (
        "Ondaero\u{2019}s cloud did not answer. Check the connection and try again",
        "Облако Ondaero не ответило. Проверьте подключение и попробуйте снова",
    ),
    (
        "That is not Ondaero\u{2019}s cloud",
        "Это не облако Ondaero",
    ),
    (
        "That code is wrong or has expired. Ask for a new one",
        "Код неверный или устарел. Запросите новый",
    ),
    (
        "Too many codes asked for. Try again in an hour",
        "Слишком много запросов кода. Попробуйте через час",
    ),
    (
        "Ondaero sends no more codes right now. Try again later",
        "Ondaero сейчас не отправляет коды. Попробуйте позже",
    ),
    (
        "Registration opens soon. For now only existing accounts sign in",
        "Регистрация скоро откроется. Пока входят только существующие аккаунты",
    ),
    ("This account is disabled", "Этот аккаунт отключён"),
    (
        "Your account has as many devices as it may. Remove one in Settings \u{2192} Account and devices on another",
        "В аккаунте уже максимум устройств. Удалите одно в Настройки \u{2192} Аккаунт и устройства на другом",
    ),
    ("Your other device said no", "Другое устройство отказало"),
    (
        "Nobody allowed it in time. Ask for a new code and try again",
        "Никто не разрешил вход вовремя. Запросите новый код и попробуйте снова",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Language;

    #[test]
    fn the_language_is_the_one_chosen_or_windows_own() {
        let asked = std::cell::Cell::new(0);
        let asked = &asked;
        let system = |russian: bool| {
            move || {
                asked.set(asked.get() + 1);
                russian
            }
        };
        assert!(!russian(code(Language::English), system(true)));
        assert!(russian(code(Language::Russian), system(false)));
        // Windows' language is asked only for System.
        assert_eq!(asked.get(), 0);
        assert!(russian(code(Language::System), system(true)));
        assert!(!russian(code(Language::System), system(false)));
        assert_eq!(asked.get(), 2);
        // System is the default, in a settings file without it too.
        assert_eq!(Language::default(), Language::System);
    }

    #[test]
    fn each_line_has_one_translation_and_english_is_the_base() {
        // Each table on its own: a date's word may be a whole line too ("Monday" alone, in another case).
        for table in [LINES, STARTS, DATE_WORDS, PATTERNS] {
            let mut seen = std::collections::HashSet::new();
            for (english, _) in table {
                assert!(seen.insert(*english), "\"{english}\" twice");
            }
        }
        for (english, russian) in LINES.iter().chain(STARTS).chain(DATE_WORDS).chain(PATTERNS) {
            assert!(!russian.is_empty(), "\"{english}\" has no Russian");
            assert!(
                !english
                    .chars()
                    .any(|c| ('\u{400}'..='\u{4ff}').contains(&c)),
                "\"{english}\" is not English"
            );
        }
    }

    #[test]
    fn a_persons_own_words_are_never_translated() {
        assert!(lines().contains_key("Home"));
        assert_eq!(tr(&own("Home")), "Home");
        assert_eq!(tr(&format!("2. {}", own("Home"))), "2. Home");
        assert_eq!(tr(&list_name("Home")), "Home");
        assert_eq!(tr(&own("")), "");
    }

    #[test]
    fn sizes_and_times_are_said_in_russian() {
        assert_eq!(
            size("3.4 MB of 12 MB \u{b7} 2.1 MB/s").as_deref(),
            Some("3.4 МБ из 12 МБ \u{b7} 2.1 МБ/с")
        );
        assert_eq!(
            size("41% \u{b7} 2.0 MB/s").as_deref(),
            Some("41% \u{b7} 2.0 МБ/с")
        );
        // Not a size: someone's own words, and bare numbers.
        assert!(size("12 MB photo").is_none() && size("5 of 10").is_none());
    }

    /// A wider pattern before a narrower one takes its lines and leaves half of them in English ("Заряд на 5 min ago").
    #[test]
    fn no_line_with_a_name_is_taken_by_another_s_pattern() {
        let mut taken = Vec::new();
        for (english, russian) in PATTERNS {
            let line = english.replace("{}", "7");
            let first = PATTERNS
                .iter()
                .find_map(|(english, russian)| fill(&line, english, russian));
            if first.as_deref() != Some(&*russian.replace("{}", "7")) {
                taken.push(format!("{english}: {first:?}"));
            }
        }
        assert!(taken.is_empty(), "{taken:#?}");
    }

    #[test]
    fn lines_with_names_in_them_keep_the_names() {
        for (english, russian) in PATTERNS {
            assert_eq!(
                english.matches("{}").count(),
                russian.matches("{}").count(),
                "{english}"
            );
            assert!(!lines().contains_key(english));
        }
        assert_eq!(
            fill(
                "Signed in to Home as Anna",
                "Signed in to {} as {}",
                "{} / {}"
            )
            .as_deref(),
            Some("Home / Anna")
        );
        assert_eq!(
            fill("Connected to Home.", "Connected to {}.", "К {}.").as_deref(),
            Some("К Home.")
        );
        assert_eq!(fill("Connected to .", "Connected to {}.", "К {}."), None);
        assert_eq!(fill("Something else", "Set up {}", "{}"), None);
    }

    #[test]
    fn the_onboarding_words_are_translated() {
        for words in [
            "Set up a new hub",
            "Join a hub",
            "Use on this device only",
            "Setup code",
            "Code from another device",
            "Code by e-mail",
            "Your name",
            "E-mail (optional)",
            "Hub name",
            "Profile",
            "Allow",
            "Deny",
            "Welcome to Ondaero",
            "Sign out of this hub?",
            // The Welcome screens.
            "Your tasks and notes on every device.",
            "Get Ondaero Hub",
            "Start it",
            "Note the setup code",
            "Continue",
            "New hub \u{2014} needs setup",
            "Waiting for approval",
            "Open Tasks",
            // Welcome v2.
            "Only on this device",
            "Everything stays here. You can connect later.",
            "Ondaero account",
            "Sign in with e-mail. Sync without your own server.",
            "Soon",
            "Your own server",
            "Ondaero Hub at home, on a Raspberry Pi or NAS.",
            "Use on this device",
            "Connect to my server",
            "The hub is already running at home or at work.",
            "Install a new server",
            "Step-by-step guide: Docker, Raspberry Pi or NAS.",
        ] {
            assert!(lines().contains_key(words), "\"{words}\" has no Russian");
        }
    }
    #[test]
    fn welcome_v2_s_screens_are_all_in_russian() {
        use crate::onboarding::Step;
        use crate::welcome::{Part, Screen, screen};
        for step in [Step::Welcome, Step::Cloud, Step::SelfHost] {
            let mut note = crate::panel::HubNote::default();
            note.flow.open();
            note.flow.go(step);
            let Screen {
                header,
                parts,
                primary,
                secondary,
                ..
            } = screen(&note).unwrap();
            let mut said: Vec<String> = header.into_iter().collect();
            for part in parts {
                match part {
                    Part::Title(words) | Part::Subtitle(words) | Part::Note(words) => {
                        said.push(words);
                    }
                    Part::Card(card) => {
                        said.extend([card.title, card.line]);
                        // "Self-host" is the same in both.
                        said.extend(card.badge.filter(|badge| badge != "Self-host"));
                    }
                    _ => {}
                }
            }
            said.extend(primary.map(|(_, words)| words));
            said.extend(secondary.map(|(_, words)| words));
            for words in said.iter().filter(|words| !words.is_empty()) {
                assert!(
                    lines().contains_key(words.as_str()),
                    "\"{words}\" has no Russian"
                );
            }
        }
    }

    #[test]
    fn dates_and_lengths_of_time_read_as_russian() {
        choose(Language::Russian);
        for (english, russian) in [
            ("Today, 29 December", "Сегодня, 29 декабря"),
            ("DECEMBER", "ДЕКАБРЬ"),
            ("resets in 6d 3h", "сброс через 6 д 3 ч"),
            ("20m", "20 мин"),
            ("Ondaero 0.8.0 for Windows", "Ondaero 0.8.0 для Windows"),
            (
                "Windows \u{2022} last online today",
                "Windows \u{2022} последний раз в сети сегодня",
            ),
            (
                "Phone \u{2022} last online 27 Nov",
                "Телефон \u{2022} последний раз в сети 27 ноя",
            ),
            (
                "Phone \u{2022} member \u{2022} last online yesterday",
                "Телефон \u{2022} участник \u{2022} последний раз в сети вчера",
            ),
            (
                "Sign in to Codex to choose from your plan\u{2019}s models",
                "Войдите в Codex, чтобы выбрать модель из вашего тарифа",
            ),
        ] {
            assert_eq!(tr(english), russian);
        }
        assert_eq!(span("Room"), None);
        assert_eq!(span(""), None);
        choose(Language::System);
    }

    #[test]
    fn the_shelf_s_hints_are_in_russian() {
        use crate::shelf::{HintState, Refusal, files_hint};
        for count in [1, 6] {
            for (dropping, over, refusal) in [
                (false, false, None),
                (true, false, None),
                (true, true, None),
                (true, true, Some(Refusal::Local)),
                (true, true, Some(Refusal::Room)),
            ] {
                for (saves, added) in [(false, false), (true, false), (false, true)] {
                    let (words, _) = files_hint(&HintState {
                        count,
                        saves,
                        dropping,
                        over,
                        refusal,
                        added,
                        share_error: None,
                    });
                    assert!(translated(&words), "\"{words}\" has no Russian");
                }
            }
        }
    }

    #[test]
    fn what_assistants_ask_is_in_russian() {
        let said = |line: &str| {
            line.split('"')
                .nth(1)
                .map(|w| w.replace("\\u{2026}", "\u{2026}"))
        };
        let model = include_str!("../approvals.rs");
        let model = model.split("#[cfg(test)]").next().unwrap();
        let fields = model
            .lines()
            .filter(|l| l.contains("=> \""))
            .filter_map(|l| {
                let words = l.split("=> ").nth(1)?;
                said(words)
            });
        // Every line the window's own code draws.
        let drawn = include_str!("approvals_view.rs").split("#[cfg(test)]");
        let drawn = drawn.take(1).flat_map(str::lines).map(str::trim);
        let drawn = drawn
            .filter(|l| l.starts_with('"') && l.contains(' '))
            .filter(|l| !l.starts_with("\"{}") && !l.contains("=>"))
            .filter_map(said);
        let time = include_str!("time_view.rs").lines();
        let time = time.filter(|l| !l.contains("=> \"") && !l.contains("isle-"));
        let time = time
            .map(str::trim)
            .filter(|l| l.contains("tr(\"") || l.contains("with_time(\"") || l.starts_with('"'));
        let time = time
            .filter_map(|l| {
                let l = l.replace("\\u{201C}", "\u{201C}");
                said(&l.replace("\\u{201D}", "\u{201D}"))
            })
            .filter(|words| words != "1:30" && !words.starts_with("{}"));
        let time: Vec<String> = time.collect();
        // Every sentence and heading of the routine's window.
        let routine = include_str!("routine_view.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap()
            .split('"')
            .skip(1)
            .step_by(2);
        let routine = routine
            .map(|l| {
                l.replace("\\u{201C}", "\u{201C}")
                    .replace("\\u{201D}", "\u{201D}")
            })
            .filter(|l| l.starts_with(char::is_uppercase) || l.contains("{done} of"));
        let routine: Vec<String> = routine.collect();
        assert!(routine.len() > 20);
        for words in &routine {
            assert!(translated(words), "\"{words}\" has no Russian");
        }
        let work = include_str!("work_view.rs").lines();
        let work =
            work.filter(|l| l.contains("tr(\"") || l.contains("=> \"") || l.contains("part(\""));
        let work = work.filter_map(|l| {
            said(
                &l.replace("\\u{2019}", "\u{2019}")
                    .replace("\"passed\" =>", "")
                    .replace("\"failed\" =>", ""),
            )
        });
        let all: Vec<String> = fields.chain(drawn).chain(work).chain(time).collect();
        assert!(all.len() > 60);
        for words in all {
            assert!(translated(&words), "\"{words}\" has no Russian");
        }
    }

    #[test]
    fn files_between_people_are_in_russian() {
        use crate::people_files::{Book, Item, not_answered, not_sent};
        let mut book = Book::default();
        let mut said: Vec<&str> = [0, 403, 404, 413, 429, 500].map(not_sent).to_vec();
        said.extend([0, 409, 500].map(not_answered));
        book.put(&serde_json::json!({"id": "a", "incoming": true, "status": "accepted"}));
        for status in [
            "offered",
            "accepted",
            "done",
            "declined",
            "cancelled",
            "expired",
        ] {
            for incoming in [true, false] {
                let item = Item::of(
                    &serde_json::json!({"id": "a", "incoming": incoming, "status": status}),
                );
                said.extend(book.words(&item.unwrap()));
            }
        }
        // Every line the Files window's own code draws.
        for line in include_str!("files_view.rs").lines() {
            let line = line.trim().trim_end_matches(',');
            if let Some(words) = line.strip_prefix('"').and_then(|l| l.strip_suffix('"'))
                && words.contains(' ')
            {
                said.push(Box::leak(
                    words
                        .replace("\\u{201C}", "\u{201C}")
                        .replace("\\u{201D}", "\u{201D}")
                        .replace("\\u{2026}", "\u{2026}")
                        .into_boxed_str(),
                ));
            }
        }
        said.extend([
            "Accept",
            "Decline",
            "Block sender",
            "Take back",
            "Download",
            "Allow again",
            "Who gets the file?",
            "You take no files from",
            "Accept a file that can run a program?",
            "Take no more files?",
            "Accept anyway",
            "from {name}",
            "to {name}",
            "Receiving\u{2026}",
            "Sending to {name}\u{2026}",
            "{name} wants to send you a file",
            "Release to send to {name}",
            "Drop it on a name to send it",
            "Drop it on a name to send it, or beside to keep it here",
            "More\u{2026}",
            "No one to send it to now",
            "Offered to {name}: waiting for a yes",
            "Not sent to {name}",
            "Six files at a time",
            "A folder can\u{2019}t be sent: zip it first",
            "A person gets files up to 25 MB",
            "The file is no longer there",
            "Not there any more: try again",
            "The file arrived damaged and was not saved. Try downloading it again.",
        ]);
        for words in said {
            assert!(translated(words), "\"{words}\" has no Russian");
        }
    }

    #[test]
    fn why_the_clipboard_is_not_sent_is_translated() {
        for words in [
            "The clipboard is busy. Try again.",
            "What is copied is marked private (a password, perhaps), so it is not sent.",
            "The copied text is too long to send. Send it as a file.",
            "There is no text on the clipboard. Copy some first.",
        ] {
            assert!(translated(words), "\"{words}\" has no Russian");
        }
    }

    #[test]
    fn the_settings_language_lines_are_translated() {
        for words in [
            "Language",
            "System",
            "System follows Windows\u{2019} display language",
            "Leave this hub",
            "Leave\u{2026}",
            "Remove\u{2026}",
            "Leave this hub?",
            "Remove this device?",
            "Your hub",
            "Add a device",
            "Settings",
            "Tasks",
            "Settings\u{2026}",
            "Tasks\u{2026}",
            "Quit Ondaero",
            "Rename list",
            "Delete list\u{2026}",
            "Undo",
        ] {
            assert!(lines().contains_key(words), "\"{words}\" has no Russian");
        }
    }

    /// Whether `words` have Russian: a whole line, or a line with a name or number in it.
    fn translated(words: &str) -> bool {
        // A person's own words stay as they are.
        words.starts_with(OWN)
            || lines().contains_key(words)
            || PATTERNS
                .iter()
                .any(|(english, russian)| fill(words, english, russian).is_some())
    }

    #[test]
    fn an_ondaero_account_s_screens_and_words_are_all_in_russian() {
        use crate::onboarding::{Entry, Step};
        use crate::welcome::{Part, screen};
        let mut said: Vec<String> = Vec::new();
        let mut note = crate::panel::HubNote::default();
        note.flow.open();
        note.flow.cloud_ready = true;
        note.flow.cloud();
        note.texts.insert(Entry::Email, "anna@example.test".into());
        let mut shown = |note: &crate::panel::HubNote| {
            let screen = screen(note).unwrap();
            said.extend(screen.header);
            for part in screen.parts {
                match part {
                    Part::Title(words)
                    | Part::Subtitle(words)
                    | Part::Note(words)
                    | Part::Link(_, words)
                    | Part::Status(words)
                    | Part::Error(words) => said.push(words),
                    Part::Field(field) => said.extend([field.label, field.hint]),
                    _ => {}
                }
            }
            said.extend(screen.primary.map(|(_, words)| words));
            said.extend(screen.secondary.map(|(_, words)| words));
        };
        shown(&note);
        note.flow.go(Step::EmailCode);
        note.flow.signup_closed = true;
        shown(&note);
        note.flow.wait("Signing in\u{2026}");
        note.flow.pending("042137", Some(0), 1);
        note.flow.status = Some("Waiting for approval\u{2026}".into());
        shown(&note);
        note.flow.recover();
        shown(&note);
        note.flow.go(Step::Email);
        shown(&note);
        note.flow.joined("Ondaero", 3);
        shown(&note);
        for problem in [
            crate::cloud::Problem::NotReached,
            crate::cloud::Problem::NotCloud,
            crate::cloud::Problem::AlreadyPaired,
            crate::cloud::Problem::WrongCode,
            crate::cloud::Problem::TooManyCodes,
            crate::cloud::Problem::TooManyTries,
            crate::cloud::Problem::Busy,
            crate::cloud::Problem::SignupClosed,
            crate::cloud::Problem::Disabled,
            crate::cloud::Problem::DeviceLimit,
            crate::cloud::Problem::Denied,
            crate::cloud::Problem::Expired,
            crate::cloud::Problem::Stopped,
        ] {
            said.push(problem.words().into());
        }
        said.extend(
            [
                "Type the 6 digits from the e-mail",
                "Can\u{2019}t reach your other devices? In 7 h a new code signs this device in without them",
                "PC signed in to your account without approval. Not you? Remove it below",
                "PC signed in to your account, allowed on one of your devices",
                "PC signed in to your account. Not you? Remove it below",
                "Laptop wants to sign in to your account. It shows 042 137.",
                "Signed in as anna@example.test",
                "Connected to your Ondaero account",
                "Sign out of this device",
                "Sign out of this device?",
                "Your tasks stay in your account; this computer stops syncing them",
                "Your tasks stay in your account. This computer stops syncing and keeps only its own",
                "They go to your Tasks list in your account",
                "Move 1 task from this device to your account?",
                "Your account has as many devices as it may. Remove one below, then allow it",
            ]
            .map(str::to_owned),
        );
        for words in said.iter().filter(|words| !words.is_empty()) {
            assert!(translated(words), "\"{words}\" has no Russian");
        }
    }

    #[test]
    fn an_account_s_new_e_mail_and_its_deleting_are_in_russian() {
        let mut said: Vec<String> = Vec::new();
        let mut note = crate::panel::HubNote {
            hub: Some("Ondaero".into()),
            role: "owner".into(),
            online: true,
            profile: true,
            cloud: true,
            account: "anna@example.test".into(),
            email_pending: true,
            ..Default::default()
        };
        let mut shown = |note: &crate::panel::HubNote| {
            for group in crate::panel::devices_groups(note) {
                said.push(group.title.into());
                for row in group.rows {
                    said.extend([row.title.to_owned(), row.subtitle.to_owned()]);
                    if let crate::panel::Control::Button(word) = row.control {
                        said.push(word.into());
                    }
                }
            }
        };
        shown(&note);
        note.delete_sent = true;
        shown(&note);
        shown(&crate::panel::HubNote {
            account_deleted: true,
            ..Default::default()
        });
        // Its API keys: a new one, the one just made, and those there are.
        let key = |write, device: &str, until: &str| crate::cloud::ApiKey {
            id: "k1".into(),
            name: "API keys".into(),
            write,
            device: device.into(),
            until: until.into(),
        };
        note.key_made = Some("odt_x".into());
        note.keys = Some(vec![
            key(true, "PC", "2027-03-18"),
            key(false, "PC", ""),
            key(false, "", "2027-03-18"),
            key(true, "", ""),
        ]);
        shown(&note);
        said.extend(crate::panel::KEY_DAYS.map(|(name, _)| name.to_owned()));
        for asked in [
            crate::panel::Key::DeleteAccount,
            crate::panel::Key::ApiToken(0),
        ] {
            let question = crate::questions::question(asked).unwrap();
            said.extend([question.title, question.subtitle, question.action].map(str::to_owned));
        }
        for problem in [
            crate::cloud::AccountProblem::NotReached,
            crate::cloud::AccountProblem::Email,
            crate::cloud::AccountProblem::Code,
            crate::cloud::AccountProblem::TooMany,
            crate::cloud::AccountProblem::MailFailed,
            crate::cloud::AccountProblem::NoEmail,
            crate::cloud::AccountProblem::ManyKeys,
        ] {
            said.push(problem.words().into());
        }
        said.extend(
            [
                "A code is on its way to new@example.test",
                "Your e-mail is changed",
                "Deleting\u{2026}",
                "Check the e-mail",
                "View only",
                "View and change",
                "Report script",
                "Type what the key is for",
                "Creating\u{2026}",
                "Copied: paste it where it is needed",
                "Couldn\u{2019}t copy the key. Try again",
            ]
            .map(str::to_owned),
        );
        for words in said.iter().filter(|words| !words.is_empty()) {
            assert!(translated(words), "\"{words}\" has no Russian");
        }
    }
}
