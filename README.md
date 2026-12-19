# Ondaero для Windows

[Download Windows x64](https://github.com/ondaero/ondaero-windows/releases) · [Code signing policy](docs/CODE_SIGNING.md) · [Privacy policy](docs/PRIVACY.md)

Ondaero for Windows brings shared tasks, reminders, file transfers and phone notifications to the desktop.
The v0.7.7 installer is unsigned. Review the privacy policy before launch. To remove the app, open
Windows Settings → Apps → Installed apps → Ondaero → Uninstall.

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

Компьютер подключается к [Ondaero Hub](https://github.com/ondaero/ondaero-hub) в «Настройки → Устройства»: хаб
находится в локальной сети сам (или его адрес вводится вручную), затем вводится код с консоли хаба для первого
устройства или код и QR-код с устройства, которое уже подключено, и там же подтверждается шестизначное число.

- Связь — WebSocket по TLS (порт 47801); сертификат хаба закрепляется при подключении, другой не примется.
- Хаб и его адреса хранятся в `%APPDATA%\Ondaero\hub.json`, токен устройства — в `sync-token.dat`, зашифрованный
  для этого пользователя Windows (DPAPI).
- По этой связи идут таймер, задачи, музыка, файлы, пульт и уведомления, звонки и заряд телефона.
- Вне дома — через VPN, который у вас уже есть (WireGuard, Tailscale, NetBird…). Адреса хаба, известные
  приглашающему устройству (домашний и через VPN), приходят вместе с кодом; если хаб не находится сам, его адрес
  вводится в «Адрес хаба (дополнительно)» при подключении.

Протокол — [docs/protocol.md в ondaero-hub](https://github.com/ondaero/ondaero-hub/blob/main/docs/protocol.md).

Старая линия первой версии хаба (`hub.txt`, `phone-token.txt`, порт 47800) используется, только пока подключения по
протоколу 2 нет; у хаба, где её закрыли (`ONDAERO_HUB_PLAIN=0`), она просто не отвечает.

## Переход с Isle

При первом запуске Ondaero переносит настройки Isle (`%APPDATA%\Isle`, `%LOCALAPPDATA%\Isle`) в свои папки и
занимает место Isle в автозапуске. Старый Isle после этого можно удалить в «Параметры → Приложения».

## Происхождение и лицензия

История исходников и проверка изменений · [Project origin](docs/PROJECT_ORIGIN.md) ·
[Ondaero and Isle](docs/ISLE_COMPARISON.md) · [Architecture](docs/ARCHITECTURE.md) ·
[Upstream review policy](docs/UPSTREAM_POLICY.md) · [Source map](docs/signpath/README.md)

Основано на **[Isle](https://github.com/zickrian/isle)** © zickrian и участники проекта (GPL-3.0-or-later) и
изменено для Ondaero. Распространяется на тех же условиях — [GPL-3.0-or-later](LICENSE). Ondaero — независимый
проект и не связан с авторами Isle.
