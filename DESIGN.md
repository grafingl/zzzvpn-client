# Карта визуальной проверки Windows

Исходный эталон имеет размер 872 × 1802. В рабочем клиенте четыре страницы. «О программе» входит в семь разделов настроек. Сетевой статистики в исходной версии клиента нет. Установщик и удаление проверяются в режиме предпросмотра. Элементы, которые рисует сама Windows, сохраняют системное оформление.

| Экран | Варианты | Реализовано | Визуальная проверка |
| --- | --- | --- | --- |
| Главная | Обычный режим, пусто, выбранный узел, отключено, подключение, включено, отключение, отказ, блокировка | home, dial, visual | power-size, reference, overview, journey, power, protection |
| Диск и таймер | Время сеанса, независимые пары меток, две темы, грани и свечение купола, растяжение обеих сторон | session, power_fx, home/black_hole | session-timer, session-marks, session-light, session-grip, session-shake, session-shake-wide, black-hole-idle |
| Двойной VPN | Пустая и неполная пара, выбор в обоих порядках, обмен, несовместимость, замена при соединении | home, directory, power_fx | compatibility, profile-chain, live-edit, landscape |
| Оболочка | Логотип и метка теста, размер, перенос, свернуть, развернуть, трей, две плашки состояния, четыре активные вкладки | shell, layout, window, art | overview, keys, landscape, restore-view, legacy-wide, dimming |
| Выбор | Quick и Pick для входа и выхода, страны, группировка по источнику, длинные имена, занятый узел | directory, groups, order | parity, journey, search, landscape-dpi |
| Серверы и избранное | Пустой список, выбор, звезда, порядок, перетаскивание, поиск, сортировка, фильтры, сворачивание, личные серверы | directory, groups, widgets | drag, editing, folds, empty, scroll, motion, grouping |
| Проверка связи | Узел, пара, группа, ход, отмена, итог | checks, directory | library, stress, editing |
| Добавление | Import, защищённое поле, профиль запроса, вставка и перетаскивание WireGuard / AmneziaWG, загрузка, ошибка, повтор, профиль маршрутизации | compact, edit, config_import, widgets | profile, profile-wireguard, profile-conf-files, profile-happ, profile-retry, empty |
| Сведения | Details, RenameManual для группы и узла, просмотр адреса, Delete, возврат к списку | compact, marquee, visual | profile-personal, profile-address-small, editing |
| Подписка | Manage, ссылка, имя, профиль, обновление, квота, срок, порядок, DeleteGroup | compact, directory | library, profile, editing |
| Нижние кнопки | Выбор TUN и прокси, оба режима Kill Switch, подтверждение и доступ по явным правилам, неизвестное состояние службы и отрисовка на малом экране | mode_picker, shell, pages | mode-picker, mode-live, mode-sizes, kill-picker, kill-live, kill-input, kill-sizes, kill-routed, kill-routed-keys, profile-kill-unknown |
| Настройки | Соединение, режим и LAN, подтверждение Kill Switch, автозапуск, часовой пояс, оформление, движение, звук, сброс, сведения о программе | pages, widgets, layout | accordion, accordion-small, accordion-arrows, panels, extras, settings-actions |
| Маршрутизация | Приложения, путь EXE, обход VPN, библиотека, добавление, выбор источника, каталог, предпросмотр, правила и DNS, подтверждение удаления, ошибка | routing_ui, applications, pages | route-apps, route-apps-wide, routing, happ-incy, extras, settings-actions |
| Диагностика | Маска IP, время, состояние службы, активный маршрут без дублирующей кнопки, возврат | compact, pages, mask | journey, faults, protection, accordion, diagnostic-view |
| Состояния управления | Фокус клавиатуры, наведение, нажатие, отключённое действие, прокрутка, подсказка, уведомление, ошибка, Fault, Demo и F8 | shell, widgets, marquee | faults, settings-keyboard, keys, power, extras, scrollbars |
| Установка и обслуживание | Чистая установка, обновление, восстановление, остаточные данные, предупреждения удаления, занятость, успех, отмена, ошибка | setup, dial, visual, snapshot | setup_preview, setup_interactions |
| Геометрия | Светлая и тёмная темы, обе ориентации клиента, горизонтальное окно установщика, минимальный и стандартный размеры, масштаб 100%, 125%, 150% и 200% | layout, shell, setup | reference, dpi, landscape-dpi, accordion-small, setup_preview, window-sizes |

Каждая строка указывает модули в crates/app/src и проверочные сценарии в tools/ui-audit. Имена кадров соответствуют названиям сценариев и отметкам shot. Сравнение включает страницу с разделителем, наложение 50% и полные кадры. Проверки без снимков используют сохранённые координаты, состояние органов управления и автоматические утверждения.

## Общие компоненты

- theme.rs задаёт палитры и локальные шрифты. visual.rs отвечает за контур, округления, срезы, растр, подписи и кнопки. art.rs содержит знаки, флаги и горизонтальную версию логотипа.
- backdrop.rs описывает фрагменты Z и их движение. Фон учитывает время, настройку интенсивности и режим энергосбережения. Положение мыши на него не влияет.
- dial.rs строит общий обод, деления и канавки. Символ и цвет зависят от настоящего состояния окна. Знак питания скрывает частицы в отключённом состоянии.
- layout.rs меняет размер окна при повороте. shell.rs выделяет независимые области для шапки, содержимого и нижних действий. Экранные координаты элементов и зоны клика вычисляются из одной геометрии.
- setup.rs использует те же материалы и разные символы операций. В режиме просмотра нажатия не запускают установку. Регистрацию, проверку файлов, повышение прав, откат и удаление выполняет прежний механизм.
