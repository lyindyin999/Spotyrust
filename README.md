# spotyrust · unified preview

Тестовая ветка клиента Spotify для macOS. Нужны Spotify Premium, Git, Xcode Command Line Tools и стабильный Rust. Первая сборка загружает закреплённый исходный код и зависимости.

```bash
git clone --branch architecture/unified-player https://github.com/lyindyin999/Spotyrust.git
cd Spotyrust
bash Build.command
```

Приложение появится в `dist/macos/spotyrust.app`. Сборка подписана локально без нотариального заверения Apple. Для создания DMG запусти `APP_ONLY=0 bash Build.command`.

**⇧⌘J** переключает Spotify и Apple Music в одном плеере. Отдельная тема Liquid Glass доступна в настройках. Вариант Spotify заменяет старый Classic и может отличаться оформлением. Клавиша **I** открывает погружение. Автоматический вход происходит через 60 секунд бездействия при воспроизведении в активном окне. Текст открывается отдельно.

При первом запуске плеер переносит совместимые параметры Studio и Classic в два общих файла `interface-unified.json` и `prefs-unified.json`. При конфликте приоритет у Studio. Старые файлы сохраняются. Не устанавливай тестовую версию поверх рабочей до проверки.

[Архитектура и проверка](ARCHITECTURE.md) · [Rustify](https://github.com/Davidonchik/rustify) · [MIT](LICENSE)
