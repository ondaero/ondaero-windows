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

/// Settings' Language, from now on.
pub fn choose(language: crate::settings::Language) {
    let chosen = match language {
        crate::settings::Language::System => 0,
        crate::settings::Language::English => 1,
        crate::settings::Language::Russian => 2,
    };
    CHOSEN.store(chosen, std::sync::atomic::Ordering::Relaxed);
}

pub fn on() -> bool {
    match CHOSEN.load(std::sync::atomic::Ordering::Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if let Ok(forced) = std::env::var("ISLE_LANG") {
            return forced.eq_ignore_ascii_case("ru");
        }
        unsafe { GetUserDefaultUILanguage() & 0x3ff == LANG_RUSSIAN }
    })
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
pub fn tr(text: &str) -> Cow<'_, str> {
    if !on() || text.is_empty() {
        return Cow::Borrowed(text);
    }
    if let Some(found) = lines().get(text) {
        return Cow::Borrowed(found);
    }
    for (start, russian) in STARTS {
        if let Some(rest) = text.strip_prefix(start)
            && !rest.is_empty()
        {
            let rest = lines().get(rest).copied().unwrap_or(rest);
            return Cow::Owned(format!("{russian}{rest}"));
        }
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
        if let Some(russian) = words().get(word) {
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

const STARTS: &[(&str, &str)] = &[
    ("Sending to ", "Отправляю на "),
    ("Receiving from ", "Принимаю от "),
    ("Sent to ", "Отправлено на "),
    ("Received from ", "Получено от "),
    ("Not sent to ", "Не отправлено на "),
    ("Not received from ", "Не получено от "),
    ("Updated ", "Обновлено "),
    ("As of ", "На "),
    ("Version ", "Версия "),
    ("Install ", "Установить "),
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
    // The Tasks window.
    ("Ondaero Tasks", "Задачи Ondaero"),
    ("Tasks\u{2026}", "Задачи\u{2026}"),
    ("Tasks", "Задачи"),
    ("Demo", "Демо"),
    ("My day", "Мой день"),
    ("Next 7 days", "Следующие 7 дней"),
    ("All tasks", "Все задачи"),
    ("Create view", "Создать представление"),
    ("My lists", "Мои списки"),
    (
        "Private My day is not available for this workspace yet",
        "Личный план на день пока недоступен для этого пространства",
    ),
    ("Invite by email", "Пригласить по email"),
    ("Email address, then Enter", "Email, затем Enter"),
    (
        "Email invites are not available on this hub",
        "Этот хаб пока не поддерживает приглашения по email",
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
        "Хаб не подтвердил приглашение по email.",
    ),
    (
        "The email invitation could not be queued.",
        "Не удалось поставить письмо в очередь.",
    ),
    (
        "This invitation code could not be accepted.",
        "Не удалось принять приглашение по этому коду.",
    ),
    ("Self-hosted mail", "Почта своего хаба"),
    ("Email invitations", "Приглашения по email"),
    ("SMTP is enabled on the hub", "SMTP настроен на хабе"),
    (
        "Set up SMTP on the hub server. Never enter SMTP credentials here.",
        "Настройте SMTP на сервере хаба. Не вводите пароль SMTP здесь.",
    ),
    (
        "Waiting for the hub to queue the invitation…",
        "Ждём подтверждения хаба…",
    ),
    (
        "Checking the invitation code…",
        "Проверяем код приглашения…",
    ),
    (
        "Too many invitations. Try again later.",
        "Слишком много приглашений. Попробуйте позже.",
    ),
    ("Hub chat", "Чат на хабе"),
    ("Hub assistant", "Ассистент хаба"),
    ("Write to Hub chat", "Сообщение в чат хаба"),
    ("Copy answer", "Копировать ответ"),
    ("Waiting for the hub…", "Ждём ответа хаба…"),
    (
        "No reply from the hub. Reopen chat to check history before sending again.",
        "Хаб не ответил. Откройте чат снова и проверьте историю перед повтором.",
    ),
    (
        "Only the text you type is sent to Hub chat. Local files are not attached.",
        "В чат хаба отправляется только введённый текст. Локальные файлы не прикрепляются.",
    ),
    (
        "Hub chat is unavailable on this hub",
        "Чат на этом хабе недоступен",
    ),
    (
        "Hub chat is limited to devices with hub owner access.",
        "Чат хаба доступен только устройствам владельца.",
    ),
    (
        "Hub chat is busy. Try again later.",
        "Чат хаба занят. Попробуйте позже.",
    ),
    (
        "Hub chat messages are limited to 4,000 bytes.",
        "Сообщение не должно превышать 4000 байт.",
    ),
    (
        "The hub could not reach the chat provider.",
        "Хаб не смог связаться с провайдером чата.",
    ),
    (
        "The hub did not accept this chat request.",
        "Хаб не принял запрос чата.",
    ),
    (
        "The hub did not return chat history.",
        "Хаб не вернул историю чата.",
    ),
    (
        "Connection lost. Check Hub chat before sending again.",
        "Связь потеряна. Проверьте историю чата перед повтором.",
    ),
    ("Connect to your Hub", "Подключиться к своему хабу"),
    (
        "Get the code from a device already paired with this Hub",
        "Возьмите код на устройстве, которое уже подключено к этому хабу",
    ),
    ("Self-hosted Hub address", "Адрес своего хаба"),
    ("Continue without a Hub", "Продолжить без хаба"),
    ("Continue", "Продолжить"),
    (
        "Host or host:port. Blank: search this network",
        "Имя или имя:порт. Пусто: поиск в этой сети",
    ),
    (
        "Enter the hub\u{2019}s host or host:port",
        "Введите имя хаба или имя:порт",
    ),
    (
        "Forget the old hub configuration",
        "Забыть прежние настройки хаба",
    ),
    (
        "Needed before joining a hub again",
        "Нужно перед новым подключением к хабу",
    ),
    ("Forget\u{2026}", "Забыть\u{2026}"),
    ("Forget", "Забыть"),
    (
        "Forget the old hub configuration?",
        "Забыть прежние настройки хаба?",
    ),
    (
        "Its address and token here are deleted",
        "Адрес и токен на этом компьютере будут удалены",
    ),
    ("Hub", "Хаб"),
    ("Not connected to a Hub", "Хаб не подключён"),
    (
        "Local tools only. Connect to sync your devices",
        "Только локальные функции. Подключите хаб для синхронизации",
    ),
    ("Connect", "Подключить"),
    ("You", "Вы"),
    ("Send", "Отправить"),
    (
        "No reply from the hub. Try again later.",
        "Хаб не ответил. Попробуйте позже.",
    ),
    (
        "No reply from the hub. Check the invitation before sending it again.",
        "Хаб не ответил. Проверьте приглашение перед повторной отправкой.",
    ),
    (
        "No reply from the hub. Check your workspaces before trying again.",
        "Хаб не ответил. Перед повтором проверьте список пространств.",
    ),
    (
        "Local tools remain available. Hub synchronization is off.",
        "Локальные инструменты доступны. Синхронизация с хабом выключена.",
    ),
    (
        "This computer already has a hub configuration; it was not changed",
        "На этом компьютере уже настроен хаб. Настройки не изменены.",
    ),
    ("New workspace", "Новое пространство"),
    (
        "Workspace name, then Enter",
        "Название пространства, затем Enter",
    ),
    ("Creating workspace…", "Создание пространства…"),
    ("Workspace created", "Пространство создано"),
    ("Workspace invitations", "Приглашения в пространства"),
    ("Accept invitation", "Принять приглашение"),
    ("Connect to your hub first", "Сначала подключитесь к хабу"),
    (
        "The hub did not create the workspace.",
        "Хаб не создал пространство.",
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
        "Хаб отклонил действие с пространством.",
    ),
    (
        "No pending workspace invitations.",
        "Нет ожидающих приглашений.",
    ),
    ("Workspace invitation accepted.", "Приглашение принято."),
    ("New list", "Новый список"),
    ("List name, then Enter", "Название списка и Enter"),
    ("Type a name first", "Сначала введите название"),
    (
        "Made-up tasks for a preview. Changes stay in this window and nothing is sent to your devices.",
        "Вымышленные задачи для предпросмотра. Изменения остаются в этом окне и не уходят на ваши устройства.",
    ),
    ("Board", "Доска"),
    ("List", "Список"),
    ("Suggestions", "Предложения"),
    ("3 days", "3 дня"),
    ("Filter", "Фильтр"),
    ("Clear completed", "Очистить выполненные"),
    ("Add a task to My day", "Добавить задачу в «Мой день»"),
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
    ("Your day is clear", "День свободен"),
    (
        "Open Suggestions to pick what to do today, or add a task below.",
        "Откройте «Предложения», чтобы выбрать дела на сегодня, или добавьте задачу ниже.",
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
        "Type a title below and press Enter to add one.",
        "Введите название ниже и нажмите Enter.",
    ),
    ("Tomorrow", "Завтра"),
    ("Upcoming", "Предстоящие"),
    ("No date", "Без срока"),
    ("Add task", "Добавить задачу"),
    ("Title, then Enter", "Название и Enter"),
    ("Add column", "Добавить колонку"),
    ("Column name, then Enter", "Название колонки и Enter"),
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
    ("Remove from My day", "Убрать из «Моего дня»"),
    ("+ Tag", "+ Тег"),
    ("Tag", "Тег"),
    ("Tags", "Теги"),
    ("New tag\u{2026}", "Новый тег\u{2026}"),
    ("Notes", "Заметки"),
    ("Add a note", "Добавить заметку"),
    ("Subtasks", "Подзадачи"),
    ("Subtask, then Enter", "Подзадача и Enter"),
    ("Add subtask", "Добавить подзадачу"),
    (
        "Not connected to the hub yet. Your tasks show here once this computer reaches it.",
        "Нет связи с хабом. Задачи появятся, когда компьютер до него достучится.",
    ),
    (
        "Not connected to the hub. Changes made now are sent once it is back.",
        "Нет связи с хабом. Изменения уйдут, когда она вернётся.",
    ),
    ("People:", "Участников:"),
    ("Pin", "Закрепить"),
    ("Nobody", "Никому"),
    ("Assigned to", "Исполнители"),
    (
        "You can only view this space: changes made here are not kept.",
        "В этом пространстве вы только смотрите: изменения не сохранятся.",
    ),
    ("Add file", "Добавить файл"),
    ("Comments", "Комментарии"),
    ("Comment, then Enter", "Комментарий, затем Enter"),
    ("Write a comment", "Написать комментарий"),
    ("Sending", "Отправляю"),
    ("Opening", "Открываю"),
    ("me", "я"),
    ("Reminder set for", "Напоминание для"),
    (
        "The hub reminds you on your devices.",
        "Хаб напомнит на ваших устройствах.",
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
        "Хаб недоступен. Попробуйте, когда связь вернётся.",
    ),
    ("The hub did not take the file.", "Хаб не принял файл."),
    ("Assigned to you:", "Вам назначили:"),
    ("Mark as done", "Выполнено"),
    ("Mark as not done", "Не выполнено"),
    ("Delete", "Удалить"),
    (
        "Overdue, due today and soon. Press + to add one to My day; nothing is added by itself.",
        "Просроченные, на сегодня и ближайшие. Нажмите +, чтобы добавить в «Мой день»; само ничего не добавляется.",
    ),
    ("Nothing to suggest right now.", "Сейчас предложить нечего."),
    (
        "Suggestions are off in Settings.",
        "Предложения выключены в настройках.",
    ),
    ("This evening", "Сегодня вечером"),
    ("Tomorrow morning", "Завтра утром"),
    ("Pick date and time\u{2026}", "Выбрать дату и время\u{2026}"),
    ("Turn off", "Выключить"),
    ("Next week", "На следующей неделе"),
    ("No due date", "Без срока"),
    ("Move to", "Перенести в"),
    ("Does not repeat", "Не повторять"),
    ("Every day", "Каждый день"),
    ("Every week", "Каждую неделю"),
    ("Every month", "Каждый месяц"),
    ("Every year", "Каждый год"),
    ("Due today", "Срок — сегодня"),
    ("Due tomorrow", "Срок — завтра"),
    ("Remind me this evening", "Напомнить сегодня вечером"),
    ("Move to the next column", "В следующую колонку"),
    ("Move to the previous column", "В предыдущую колонку"),
    ("Everything", "Всё"),
    ("Not done", "Не выполненные"),
    ("Overdue", "Просроченные"),
    ("Make it all day", "На весь день"),
    ("Set a time", "Указать время"),
    ("Remind me on", "Напомнить"),
    ("Due on", "Срок:"),
    ("Save", "Сохранить"),
    ("Clear", "Очистить"),
    ("Create a view", "Создать представление"),
    (
        "A view gathers tasks from every list. Pick how it is organized.",
        "Представление собирает задачи из всех списков. Выберите, как их упорядочить.",
    ),
    ("Create", "Создать"),
    ("New task", "Новая задача"),
    ("Task title", "Название задачи"),
    ("Goes to", "Попадёт в"),
    ("By due date", "По сроку"),
    (
        "Today, tomorrow, later and no date, from every list",
        "Сегодня, завтра, позже и без срока — из всех списков",
    ),
    ("By list and board", "По спискам и доскам"),
    (
        "Every list and board, one after another",
        "Все списки и доски подряд",
    ),
    ("Completed tasks", "Выполненные задачи"),
    ("What was done, newest first", "Что сделано, сначала новое"),
    (
        "Search tasks, notes, subtasks and tags",
        "Поиск по задачам, заметкам, подзадачам и тегам",
    ),
    (
        "Type to search. Enter opens the first result, Esc closes.",
        "Начните вводить. Enter откроет первый результат, Esc закроет.",
    ),
    ("No results", "Ничего не найдено"),
    (
        "Try other words, or look in Completed.",
        "Попробуйте другие слова.",
    ),
    ("Completed", "Выполнено"),
    (
        "What happened in this window. A preview: nothing here reaches your phone or Windows.",
        "Что происходило в этом окне. Предпросмотр: отсюда ничего не уходит на телефон или в Windows.",
    ),
    ("Nothing new", "Ничего нового"),
    ("Tasks settings", "Настройки задач"),
    ("Theme", "Тема"),
    ("As Windows", "Как в Windows"),
    ("Light", "Светлая"),
    ("Week starts on", "Неделя начинается с"),
    ("Sunday", "Воскресенья"),
    ("Monday", "Понедельника"),
    ("Opens on", "Открывать"),
    ("Tomorrow morning is", "«Завтра утром» — это"),
    ("My day suggestions", "Предложения в «Моём дне»"),
    ("Calendar and reminders", "Календарь и напоминания"),
    (
        "Tasks with a due date show in Calendar. Ondaero's own calendar and its accounts stay in Settings \u{2192} Calendar.",
        "Задачи со сроком видны в «Календаре». Календарь Ondaero и его учётные записи — в «Настройки \u{2192} Календарь».",
    ),
    (
        "Reminders here are a preview: they are saved in this window and are not delivered as notifications.",
        "Напоминания здесь — предпросмотр: они сохраняются в этом окне и не приходят уведомлениями.",
    ),
    ("Keys", "Клавиши"),
    (
        "1 My day \u{2022} 2 Next 7 days \u{2022} 3 All tasks \u{2022} 4 Calendar \u{2022} N new task \u{2022} Ctrl+F search \u{2022} \u{2191}\u{2193} move \u{2022} Enter open \u{2022} Space done \u{2022} Ctrl+\u{2190}\u{2192} move a card \u{2022} Del delete \u{2022} Ctrl+Z undo \u{2022} Esc close",
        "1 Мой день \u{2022} 2 7 дней \u{2022} 3 Все задачи \u{2022} 4 Календарь \u{2022} N новая задача \u{2022} Ctrl+F поиск \u{2022} \u{2191}\u{2193} выбор \u{2022} Enter открыть \u{2022} Пробел выполнено \u{2022} Ctrl+\u{2190}\u{2192} карточку в колонку \u{2022} Del удалить \u{2022} Ctrl+Z отменить \u{2022} Esc закрыть",
    ),
    ("Task deleted", "Задача удалена"),
    ("Tasks deleted:", "Удалено задач:"),
    (
        "Only those who may change these tasks delete them",
        "Удалять задачи могут только те, кто может их менять",
    ),
    ("It was deleted meanwhile", "Её уже удалили"),
    ("Restored", "Восстановлено"),
    ("Rename list", "Переименовать список"),
    ("Delete list\u{2026}", "Удалить список\u{2026}"),
    ("Delete this list?", "Удалить этот список?"),
    ("It has no tasks.", "Задач в нём нет."),
    (
        "Its 1 task goes with it.",
        "Вместе с ним удалится 1 задача.",
    ),
    ("Tasks that go with it:", "Вместе с ним удалится задач:"),
    (
        "for everyone in its space.",
        "у всех участников пространства.",
    ),
    ("This can't be undone.", "Это нельзя отменить."),
    ("List deleted:", "Список удалён:"),
    ("This list can't be deleted", "Этот список нельзя удалить"),
    (
        "The hub did not delete the list: only its space's editors may",
        "Хаб не удалил список: это могут только редакторы пространства",
    ),
    (
        "The hub did not delete the list: it is your default list",
        "Хаб не удалил список: это ваш список по умолчанию",
    ),
    (
        "The hub could not delete the list. It is back as it was.",
        "Хаб не смог удалить список. Он вернулся как был.",
    ),
    ("Completed tasks cleared:", "Выполненных удалено:"),
    ("View created", "Представление создано"),
    ("Added to", "Добавлено в"),
    ("Added to My day:", "В «Мой день»:"),
    ("Moved to", "Перенесено в"),
    ("Moved", "Перемещено"),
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
    ("Music", "Музыка"),
    ("Lyrics", "Текст песни"),
    ("Assistant", "Ассистент"),
    ("AI Assistant", "ИИ-ассистент"),
    ("AI Agents", "ИИ-агенты"),
    ("AI Usage", "Лимиты ИИ"),
    ("Usage", "Лимиты"),
    ("Notifications", "Уведомления"),
    ("Focus", "Фокус"),
    ("Reminders", "Напоминания"),
    ("Calendar", "Календарь"),
    ("Clipboard", "Буфер обмена"),
    ("Files", "Файлы"),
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
    ("Settings", "Настройки"),
    ("Ondaero Settings", "Настройки Ondaero"),
    ("Ondaero Assistant", "Ассистент Ondaero"),
    ("Ondaero Calendar", "Календарь Ondaero"),
    ("Alerts", "Оповещения"),
    ("Pages", "Страницы"),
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
    ("Clear", "Очистить"),
    ("Clear all", "Очистить всё"),
    ("Clear history", "Очистить историю"),
    ("Copy", "Копировать"),
    ("Copied", "Скопировано"),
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
    ("Shortcut", "Сочетание"),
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
    ("Window at the top", "Окно сверху"),
    ("Over windows", "Поверх окон"),
    ("Its own space", "Своё место"),
    (
        "Its own space: windows stay below the island, as below a notch",
        "Своё место: окна остаются под островом, как под вырезом",
    ),
    ("Taller page", "Высокая страница"),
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
    ("Bluetooth battery", "Заряд Bluetooth"),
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
    ("No reminders", "Нет напоминаний"),
    ("New reminder", "Новое напоминание"),
    ("Reminder", "Напоминание"),
    ("Add to Reminders", "Добавить в напоминания"),
    ("Added to Reminders", "Добавлено в напоминания"),
    ("A list of things to do", "Список дел"),
    ("No events", "Нет событий"),
    ("New event", "Новое событие"),
    ("All day", "Весь день"),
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
    (
        "Copies made in it are never kept",
        "Копии из него не сохраняются",
    ),
    ("Add an app", "Добавить приложение"),
    (
        "Open the app first, then add it here",
        "Сначала откройте приложение, потом добавьте его сюда",
    ),
    (
        "One that copied lately, or one open now",
        "Недавно копировавшее или открытое сейчас",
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
    ("Ask again.", "Спросите снова."),
    ("Asked to run it", "Просит выполнить"),
    ("Ondaero wants to run this", "Ondaero хочет выполнить это"),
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
        "Opens the assistant, ready to type to",
        "Открывает ассистента для ввода",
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
    ("Several plans", "Несколько планов"),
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
        "Leave a small tab at the top when the island hides",
        "Оставлять маленький язычок сверху, когда остров скрыт",
    ),
    ("Hide in full screen", "Скрывать в полноэкранном режиме"),
    ("Reveal in full screen", "Показывать в полноэкранном режиме"),
    (
        "Out of the way of games, videos and anything full screen",
        "Не мешать играм, видео и всему полноэкранному",
    ),
    (
        "Push the pointer up against the top of a full-screen app to show the island",
        "Упритесь указателем в верх полноэкранного приложения, чтобы показать остров",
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
    ("As Windows", "Как в Windows"),
    ("As system", "Как в системе"),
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
    ("Today", "Сегодня"),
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
];
