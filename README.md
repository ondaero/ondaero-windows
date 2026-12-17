# Ondaero для Windows

«Остров» вверху экрана Windows 10 и 11 — часть экосистемы [Ondaero](https://github.com/ondaero/ondaero).

Музыка с текстом песни в такт, звонки и сообщения с телефона (принять, без звука, отклонить, ответить), таймер
фокуса, задачи и напоминания, календарь, «Полка» для файлов (отправка на любое своё устройство), уведомления,
заряд, ассистент через ваших ИИ-агентов (Claude Code, Codex и другие). Связь с телефоном и другими компьютерами —
через [Ondaero Hub](https://github.com/ondaero/ondaero-hub).

## Сборка и установка

Нужны Rust (1.88+) и Windows 10 2004+ / 11.

```powershell
.\install-local.ps1
```

Собирает `ondaero.exe`, кладёт в `%LOCALAPPDATA%\Programs\Ondaero` и запускает. Установщик для раздачи —
`packaging/windows/ondaero.iss` (Inno Setup 6.6+).

Проверки: `cargo test --release`, `cargo clippy --release`.

Общий с Linux код и иконки — в [ondaero-core](https://github.com/ondaero/ondaero-core).

## Задачи

Окно «Задачи» открывается из меню значка в трее или командой `ondaero.exe --tasks`. Задачи, списки и общие
пространства — с хаба (протокол — `docs/protocol.md` в ondaero-hub): «Мой день», «Следующие 7 дней», календарь,
закрепление, теги, подзадачи, срок и отдельное напоминание (его присылает хаб), исполнители и комментарии в общих
пространствах, файлы на задаче (до 25 МБ). Изменения сразу уходят на хаб и все устройства; сделанные без связи
уходят, когда она вернётся. В пространстве, где вы только наблюдатель, изменения не сохраняются. Карта экранов —
[docs/tasks-map.md](docs/tasks-map.md).

## Связь с сервером

Адреса сервера — в `%APPDATA%\Ondaero\hub.txt` (по строке, сначала адрес через VPN, потом домашний), токен
подключения — в `%APPDATA%\Ondaero\phone-token.txt`. Устройство само регистрируется и хранит свой токен в
`sync-token.txt`. Протокол — [ondaero/docs/sync-protocol.md](https://github.com/ondaero/ondaero/blob/main/docs/sync-protocol.md).

## Переход с Isle

При первом запуске Ondaero переносит настройки Isle (`%APPDATA%\Isle`, `%LOCALAPPDATA%\Isle`) в свои папки и
занимает место Isle в автозапуске. Старый Isle после этого можно удалить в «Параметры → Приложения».

## Происхождение и лицензия

Основано на **[Isle](https://github.com/zickrian/isle)** © zickrian и участники проекта (GPL-3.0-or-later) и
изменено для Ondaero. Распространяется на тех же условиях — [GPL-3.0-or-later](LICENSE). Ondaero — независимый
проект и не связан с авторами Isle.
