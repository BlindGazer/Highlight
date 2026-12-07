# Highlight

**Русский** | [English](README_EN.md)

[![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)](https://www.microsoft.com/windows/windows-11)
[![Rust Edition 2024](https://img.shields.io/badge/Rust-Edition%202024-CE422B)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![Win32: windows-sys 0.61.2](https://img.shields.io/badge/Win32-windows--sys%200.61.2-087E8B)](https://docs.rs/windows-sys/0.61.2/)
[![GPUI 0.2.2: эксперимент](https://img.shields.io/badge/GPUI-0.2.2%20%28smoke%20test%29-B76E00)](https://docs.rs/gpui/0.2.2/)
[![DSH >=0.2.2-rc.5](https://img.shields.io/badge/DSH-%3E%3D0.2.2--rc.5-4B32C3)](https://github.com/deepseek-ai/deepseek-harness)
[![Лицензия ISC](https://img.shields.io/badge/license-ISC-568814)](LICENSE.md)

Лёгкая утилита экранной разметки для Windows 11. Пользователь рисует поверх экрана и вызывает штатные «Ножницы» горячими клавишами или кнопкой с иконкой. Собран локальный Win32-прототип; это не MVP. Минимальное окно GPUI запускается, но это не подтверждает пригодность GPUI для захвата.

**Следующее действие для Разработчика (`h1-mvp`):** проверь оба способа захвата на одном SDR-мониторе по [чек-листу эксперимента](docs/decisions/0001-overlay.md#сборка-и-ручная-проверка). Критерий — 10/10 попыток для каждого способа на одной сборке и конфигурации. Зафиксируй результаты и остановись на передаче; до технического допуска не начинай полноценную панель.

## Установка и запуск на Windows 11

### Скачать готовый EXE с GitHub

Отдельного установщика MSI или Setup.exe пока нет. [GitHub Actions](.github/workflows/windows-exe.yml) собирает EXE для Windows x64 после каждого push. Чтобы получить его без установки Rust или Visual Studio:

1. Войди в GitHub и открой **Actions → Build Windows EXE**. Выбери запуск для нужного коммита и дождись зелёной отметки. Если сборка упала, открой журнал шага с ошибкой.
2. На странице запуска в разделе **Artifacts** скачай архив `highlight-windows-x64-…`, распакуй его и запусти `highlight.exe`. **Code → Download ZIP** скачивает исходники, а не программу.

**Для владельца репозитория:** чтобы появилась первая сборка, включи GitHub Actions и отправь исходники, `Cargo.lock`, `LICENSE.md` и файл workflow. Артефакт хранится до 14 дней. Для новой сборки можно выбрать **Run workflow**, если workflow уже есть в основной ветке. Это тестовая сборка, не публикация в **Releases** и не подтверждение работы захвата на Windows 11.

### Собрать из исходников

1. Установи [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/): выбери «Разработка классических приложений на C++» с инструментами MSVC для x64 и Windows SDK.
2. Установи [Rust через rustup](https://rustup.rs/) с набором инструментов `stable-x86_64-pc-windows-msvc`. DSH и GPUI для запуска Win32-прототипа не нужны.
3. Скачай или клонируй исходники. Открой PowerShell в корне проекта (рядом с `Cargo.toml`), собери и запусти приложение:

   ```powershell
   cargo +stable-x86_64-pc-windows-msvc build --locked --release --bin highlight
   .\target\release\highlight.exe
   ```

Нажми `Ctrl+Alt+H`, чтобы включить разметку. Левой кнопкой мыши нарисуй линию, правой — рамку. Нажми `Ctrl+Alt+H` ещё раз, чтобы закрыть разметку.

## Проверки для разработки

Из корня проекта на Windows:

| Команда | Что проверяет |
| --- | --- |
| `cargo test --locked --release --bin highlight` | Модульные тесты Win32-прототипа, как в GitHub Actions. |
| `cargo clippy --locked --release --bin highlight -- -D warnings` | Статический анализ; предупреждения считаются ошибками. |

Эти команды не проверяют содержимое снимка. Для этого нужен [ручной эксперимент на Windows 11](docs/decisions/0001-overlay.md#сборка-и-ручная-проверка).

## Документация

- [Правила проекта и карта размещения файлов](AGENTS.md)
- [Цель и границы продукта](docs/product.md)
- [Предложение MVP и критерии приёмки](openspec/changes/h1-mvp/proposal.md)
- [Обновлённый макет с кнопкой снимка](docs/design/mvp-preview.html) — иллюстрация, не проверка работы ОС.
