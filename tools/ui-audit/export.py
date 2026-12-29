"""Export only reviewed, unmodified WGPU frames and the Windows source set."""
from pathlib import Path
from html import escape
import argparse
import hashlib
import shutil
import zipfile
from capture import HERE, OUT, REPO
from verify import verify

ALBUM = [
    ('power-size','Размер кнопки · 80%',[
        ('power-size/portrait','Портретное окно','Диаметр 214 пикселей при 448 × 926'),
        ('power-size/double','Двойной VPN','Оба участка маршрута видны под кнопкой'),
        ('power-size/wide','Широкое окно','Диаметр 209 пикселей при 754 × 558'),
        ('power-size/wide-double','Двойной VPN в широком окне','Одинаковый масштаб для двух режимов'),
    ]),
    ('home','Главная',[
        ('overview/single','Обычный VPN','Германия, соединение выключено'),
        ('journey/connected','Двойной VPN','Тестовое подключение через Швецию и Германию'),
        ('overview/double-light','Светлая тема','Независимый выбор входа и выхода'),
        ('overview/incomplete','Не хватает входа','Прежний сервер остаётся выходом'),
        ('journey/connecting','Подключение','Оранжевые сегменты отмечают переход'),
        ('journey/failed','Ошибка','Короткая причина и переход к подробностям'),
    ]),
    ('route','Выбор страны',[
        ('overview/entry','Страна входа','Пинг пары при фиксированном выходе'),
        ('overview/exit','Страна выхода','Текущий вход занят'),
        ('journey/german-nodes','Два узла одной страны','Совпадающие имена из разных подписок'),
        ('journey/swapped','Обмен узлами','Вход и выход поменялись местами'),
        ('compatibility/rejected','Несовместимый маршрут','Для обратного направления требуется UDP'),
        ('live-edit/staged','Незаконченный выбор','До подтверждения остаётся один активный сервер'),
    ]),
    ('library','Серверы и подписки',[
        ('profile/reopened','Подписка после перезапуска','Флаги и эмодзи из тестовых данных'),
        ('overview/servers','Серверы','Обновление и проверка группы разделены'),
        ('overview/stars','Избранное','Те же действия над узлами'),
        ('search/zwj','Поиск по эмодзи','Последовательность с оттенком кожи и ZWJ'),
        ('profile/scrolling-later','Прокрутка длинного имени','Подсказка с исходной подписью'),
        ('search/frankfurt','Сведения об узле','Страна из названия, источник и параметры'),
        ('library/manage','Управление подпиской','Ссылка скрыта до отдельной команды'),
        ('editing/renamed','Переименование','Вставка Unicode в поле'),
        ('library/import','Импорт','Ручной ввод и вставка из буфера'),
        ('library/sort','Сортировка','Порядок внутри подписки'),
        ('library/filter','Фильтр','Выбор страны'),
        ('stress/all','Проверка большой группы','Прогресс и отмена на наборе из 500 строк'),
    ]),
    ('profiles','Импорт и личные серверы',[
        ('profile-happ/happ-mode','Профиль Happ','Вставленная ссылка остаётся скрытой'),
        ('profile-happ/added','Подписка Xray JSON','Шесть узлов из тестового ответа для Happ'),
        ('profile-retry/unsupported','Повторный запрос','Стандартный профиль выбирает пользователь'),
        ('folds/again','После перезапуска','«Север» остался свёрнутым при смене порядка'),
        ('folds/restored','Раскрытие в поиске','Все списки запомнили новый выбор'),
        ('profile-personal/reopened','Личные имена','Группа и узел после перезапуска клиента'),
        ('profile-personal/edit','Название сервера','Сохранение, возврат исходного имени и отмена'),
        ('profile-personal/masked','Адрес скрыт','Показать адрес можно даже без подключения'),
        ('profile-personal/revealed','IP сервера','В примере используется тестовый IPv4'),
        ('profile-personal/hostname','Домен сервера','Имя из записи без сетевого запроса'),
        ('profile-address-small/visible','IPv6 без прокрутки','Тестовый адрес при размере 364 × 524'),
        ('profile-address-small/reopened','Длинная подпись','Сохранённое имя в маленьком окне'),
    ]),
    ('settings','Настройки',[
        ('overview/settings','Соединение','Первый экран настроек'),
        ('accordion/route','Маршрутизация','Профили раскрываются в общем списке'),
        ('accordion/diagnostics','Диагностика','Краткая проверка внутри настроек'),
        ('accordion-small/route','Узкое окно','Маршрутизация при 364 × 524 и тексте 120%'),
        ('accordion/appearance','Раздел раскрыт','Повторное нажатие сворачивает раздел'),
        ('accordion/appearance-closed','Раздел свёрнут','Все семь заголовков доступны'),
        ('accordion-small/small-closed','Свёрнутый список','364 × 524, текст 120%'),
        ('routing/happ','Профиль Happ','Проверка локального примера'),
        ('routing/incy','Профиль INCY','Правила и DNS из тестового набора'),
        ('panels/login','Автозапуск','Выбор поведения при входе'),
        ('panels/zone','Часовой пояс','Исходная зона и текущие показания'),
        ('journey/diagnostics','Диагностика','Маска IP, время и проверка маршрута'),
        ('panels/visual','Оформление','Тема и движение'),
        ('panels/sound','Звуки','Громкость по группам'),
        ('panels/about','О программе','Версия клиента и команды'),
        ('protection/blocked','Сеть закрыта','Тест блокировки без подключения'),
        ('protection/guarded','Защита активна','Прокси и Kill Switch на стенде'),
        ('journey/fault','Действия при ошибке','Повтор, выбор сервера или диагностика'),
    ]),
    ('size','Размеры окна',[
        ('empty/empty-home','Пустой профиль','Режим доступен сразу'),
        ('empty/empty-picker','Пустой список','Переход к добавлению подписки'),
        ('overview/min-double','364 × 524','Увеличенный текст в светлой теме'),
        ('dpi/dark125-min','Масштаб 125%','Отрисовка egui, текст 120%'),
        ('dpi/dark150-min','Масштаб 150%','Отрисовка egui, текст 120%'),
        ('scroll/last','Последние строки','Прокрутка до конца каталога'),
    ]),
    ('setup','Обслуживание',[
        ('setup-new/preview','Установка','Предпросмотр без установки'),
        ('setup-update/preview','Обновление','Предпросмотр с сохранением данных'),
        ('setup-confirm/preview','Подтверждение удаления','Предпросмотр без удаления'),
    ]),
]


# Add the new journeys to the same gallery as the baseline regression cases.
ALBUM.insert(1, ('changes','Окно и списки',[
    ('window-sizes/original','Размер до поворота','Пользовательская ширина и высота 413 × 783'),
    ('window-sizes/custom-wide','Горизонтальный режим','Отдельный сохранённый размер 754 × 558'),
    ('window-sizes/returned','После поворота','Исходный размер окна восстановлен'),
    ('grouping/subscriptions','По подпискам','Начальная группировка всех пяти списков'),
    ('grouping/countries','По странам','Подпись и значок отражают выбранный режим'),
    ('diagnostic-view/diagnostics','Диагностика','Сведения о подключении без дублирующей кнопки'),
    ('scrollbars/held','Удержание ползунка','Светлый ползунок фильтра при нажатии'),
    ('scrollbars/light-held','Светлая тема','Контрастная полоса при перетаскивании'),
    ('scrollbars/settings-held','Прокрутка настроек','Та же индикация на длинной странице'),
]))
ALBUM.insert(1, ('wide','Горизонтальное окно',[
    ('landscape/wide','Один узел','Состояние слева, маршрут справа'),
    ('landscape/selected','Двойной VPN','Вход и выход после выбора страны'),
    ('landscape/pick','Выбор входа','Прежний выход остаётся выбранным'),
    ('landscape/servers','Серверы','Группы и строки прокручиваются отдельно от диска'),
    ('landscape/stars','Избранное','Сохранены действия со строкой узла'),
    ('landscape/paper','Светлая тема','Настройки связи в правой колонке'),
    ('landscape-dpi/wide-200','Масштаб 200%','Два узла при увеличенном тексте'),
    ('landscape-dpi/mini-125','Компактный размер','Проверка полей при масштабе 125%'),
    ('restore-view/restored','После перезапуска','Сохранён размер и выбор режима'),
]))
ALBUM.insert(-1,('states','Состояния и команды',[
    ('power/hold','Удержание','Геометрия области нажатия постоянна'),
    ('journey/disconnect','Отключение','Переход к отключённому состоянию'),
    ('keys/focus','Клавиатура','Фокус на кнопке питания'),
    ('faults/scenarios','Сценарии F8','Только для изолированного клиента'),
    ('faults/offline','Нет интернета','Имитация недоступной сети'),
    ('faults/timeout','Сервер не отвечает','Короткое сообщение на главной'),
    ('faults/lost','Обрыв соединения','Имитация потери связи'),
    ('faults/explanation','Подробности','Доступны повторная попытка и выбор другого сервера'),
    ('faults/diagnosis','Переход к диагностике','Возврат по стрелке в шапке'),
    ('extras/tip','Подсказка','Подсказка над звездой'),
    ('library/updating','Обновление','Ожидание нового списка'),
    ('library/ping','Проверка связи','Измерение и выбранный сервер'),
    ('editing/delete-node','Удаление узла','Подтверждение перед удалением'),
    ('editing/delete-feed','Удаление подписки','Предупреждение об изменении маршрута'),
    ('settings-actions/reset','Сброс оформления','Настройки подключения сохраняются'),
    ('settings-keyboard/focus','Фокус раздела','Обводка при навигации с клавиатуры'),
    ('extras/add','Профиль маршрутизации','Локальный файл, ввод и каталог'),
    ('happ-incy/selected-incy','INCY','Действия с установленным тестовым профилем'),
]))
ALBUM[-1]=('setup','Установщик и удаление',[
    ('setup-new/preview','Установка','На чистом компьютере удаление недоступно'),
    ('setup-update/preview','Обновление','Сохранение профилей и настроек'),
    ('setup-repair-legacy/preview','Восстановление','Неполная установка'),
    ('setup-data/preview','Остаточные данные','Установка с сохранением профилей'),
    ('setup-progress-4/preview','Выполнение','Подпись этапа и индикатор прогресса'),
    ('setup-success/preview','Завершение','Кнопка запуска клиента'),
    ('setup-error/preview','Сбой обновления','Предупреждение и повторная попытка'),
    ('setup-confirm/preview','Полное удаление','Два предупреждения и отдельное подтверждение'),
    ('setup-cleanup/preview','Очистка','Ход удаления сохранённых данных'),
    ('setup-repair/preview','Восстановление','Светлое горизонтальное окно'),
    ('setup-cancelled/preview','Отмена','Возврат к повторной попытке'),
    ('setup-removal-wide/preview','Программа удаления','Подтверждение в горизонтальном окне'),
    ('setup-removal/preview','Предупреждения','Запуск отдельной программы удаления'),
    ('setup-removal-busy/preview','Удаление','Тестовый этап отключения'),
    ('setup-removal-ready/preview','Завершение','Статус после удаления'),
    ('setup-removal-error/preview','Ошибка удаления','Инструкция по восстановлению'),
    ('controls-update/horizontal','Переключатели','Светлая тема, громкость 67% и горизонтальное окно'),
    ('setup-wide-200/preview','Масштаб 200%','Вид окна восстановления'),
])

def all_frames(dist):
    """Include every fresh frame, not the contents of the scratch profile."""
    from setup_preview import SCENES,REMOVAL
    frames=[]
    for f in sorted((HERE/'cases').glob('*.txt')):
        frames.extend((f.stem, line.split()[1]) for line in f.read_text(encoding="utf-8").splitlines() if line.startswith("shot "))
    frames.extend(('setup-'+scene,"preview") for scene in [*SCENES,*REMOVAL])
    for name in ['update','absent','high-dpi']:
        frames.extend(('controls-'+name,shot) for shot in (['slider','horizontal'] if name=='absent' else ['slider','horizontal','confirm']))
    folder=dist/'Screenshots'
    folder.mkdir(exist_ok=True,parents=True)
    links=[]
    names=set()
    for case, key in frames:
        src=OUT/case/(key+'.png')
        target=folder/f'{case}-{key}.png'
        assert target.name not in names and src.is_file(),src
        names.add(target.name)
        shutil.copyfile(src,target)
        links.append(f'<a href="Screenshots/{target.name}" target="_blank" rel="noopener">{case} / {key}</a>')
    pages=''.join(links)
    (dist/'frames.html').write_text(f'''<!doctype html><html lang="ru"><meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1"><title>Все кадры ZZZvpn</title>
    <style>body{{margin:3vw;background:#0e0e10;color:white;font:16px/1.6 "Segoe UI",sans-serif}}a{{color:#fff405;display:block;margin:.4em 0;overflow-wrap:anywhere}}section{{columns:300px 3}}section a{{color:#ededee}}a:hover{{color:#fff405}}</style>
    <a href="index.html">← Галерея</a><h1>Все кадры · {len(names)}</h1>
    <p>Порядок соответствует именам сценариев. Каждый PNG открывается в исходном размере.</p><section>{pages}</section></html>''',encoding="utf-8")
    print(len(names),'complete raw screenshots')

def render_gallery(dist):
    all_frames(dist)
    folders = dist/'Screenshots'
    folders.mkdir(parents=True,exist_ok=True)
    links=[]
    content=[]
    for group,title,items in ALBUM:
        links.append(f'<a href="#{group}">{escape(title)}</a>')
        cards=[]
        for entry,name,detail in items:
            src=OUT/(entry+'.png')
            assert src.stat().st_size>10000, src
            target=folders/(entry.replace('/','-')+'.png')
            shutil.copyfile(src,target)
            href='Screenshots/'+target.name
            cards.append(f'<figure><a href="{href}" target="_blank" rel="noopener"><img src="{href}" alt="{escape(name)}" loading="lazy"></a>'
                         f'<figcaption><strong>{escape(name)}</strong><span>{escape(detail)}</span></figcaption></figure>')
        content.append(f'<section id="{group}"><h2>{title}</h2><div class="grid">{"".join(cards)}</div></section>')
    movie = '<a href="ZZZvpn-Background.mp4">Переход между вкладками</a>' if (dist/"ZZZvpn-Background.mp4").is_file() else ""
    if (dist/'Comparison/button-80.png').is_file():
        movie += '<a href="Comparison/button-80.png">Кнопка до и после</a>'
    page="""<!doctype html>
<html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>ZZZvpn 1.0 · Интерфейс Windows</title>
<style>
*{box-sizing:border-box}html{scroll-behavior:smooth;scroll-padding-top:104px;color-scheme:dark}
body{margin:0;background:#0e0e10;color:#f8f8fb;font:16px/1.5 "Segoe UI",sans-serif}main,nav{max-width:1180px;width:92%;margin:auto}
header{padding:42px 0 25px}header b{font-weight:750;color:#c5c6ce}h1{font-size:clamp(2rem,4.7vw,4rem);font-style:italic;letter-spacing:-.04em;margin:8px 0;line-height:1.13}
em{color:#fff405}p{color:#bfc1c9;max-width:780px;margin:12px 0}a{color:inherit;text-underline-offset:4px}a:hover{color:#fff405}
aside{background:#0e0e10f5;border-block:1px solid #33353b;position:sticky;top:0;z-index:2}nav{display:flex;flex-wrap:wrap;gap:8px 24px;padding:14px 0;font-weight:600}
nav a{text-decoration:none}nav a:hover{text-decoration:underline}h2{font-size:clamp(1.5rem,3vw,2.1rem);margin:44px 0 20px;letter-spacing:-.025em}
.grid{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:22px;align-items:start}
figure{margin:0}figure a{display:block;cursor:zoom-in}img{display:block;width:100%;height:auto;border-radius:14px;border:2px solid #000}
figcaption{padding:12px 3px 20px}figcaption>*{display:block}figcaption span{color:#b6b8bf;font-size:14px}
footer{padding:36px 0 80px;color:#b6b8bf}footer a{margin-right:24px}
.actions{display:flex;gap:.5em;flex-wrap:wrap;margin:24px 0 30px}.actions a{padding:.68em 1.4em;background:#1d1c1e;color:white;font-weight:800;font-style:italic;text-decoration:none;border:2px solid #000;border-radius:26px 8px 26px 26px;box-shadow:0 3px #000}.actions a:first-child,.actions a:hover{color:#060606;background:#fff405}
@media(max-width:850px){.grid{grid-template-columns:repeat(2,minmax(0,1fr))}aside{position:static}html{scroll-padding-top:10px}}
@media(max-width:535px){.grid{grid-template-columns:1fr}}
@media(prefers-reduced-motion:reduce){html{scroll-behavior:auto}}
</style></head>
<body><main id="top"><header><b>ZZZvpn 1.0 &nbsp;·&nbsp; Windows x64</b>
<h1>ZZZvpn <em>для Windows</em></h1>
<p>Кадры из приложения с тестовыми данными. Состояния подключения и защиты смоделированы. Установщик и программа удаления запущены только в режиме предпросмотра. Нажмите на снимок, чтобы открыть его в исходном размере.</p>
<div class="actions"><a href="Comparison/index.html">Сравнить с эталоном</a><a href="Comparison/side-by-side.png">Рядом</a><a href="Comparison/overlay-50.png">Наложение 50%</a><a href="frames.html">Все кадры</a>""" + movie + """</div>
<p><a href="DESIGN.md">Карта экранов</a> &nbsp;·&nbsp; <a href="COMPLIANCE.md">Сравнение команд</a> &nbsp;·&nbsp; <a href="TESTING.md">Результаты проверок</a></p></header></main>
<aside><nav>""" + ''.join(links) + """</nav></aside><main>""" + ''.join(content) + """
<footer><a href="#top">Наверх</a><a href="README.md">Руководство</a><a href="SHA256SUMS.txt">Контрольные суммы</a></footer>
</main></body></html>"""
    (dist/'index.html').write_text(page,encoding='utf-8')


def source_zip(dist):
    files=[f for root in ('.cargo','crates','installer','tools') for f in (REPO/root).rglob('*')
           if f.is_file() and '__pycache__' not in f.parts and f.suffix not in ('.pyc','.tmp','.log','.exe','.zzzfp')]
    files.extend(REPO/name for name in ['Cargo.toml','Cargo.lock','rustfmt.toml','.gitignore','build.ps1','build.sh',
                                        'ASSETS.md','BUTTONS.md','CHANGES.md','COMPLIANCE.md','README.md','TESTING.md','DESIGN.md'])
    out=dist/'ZZZvpn-Source.zip'
    with zipfile.ZipFile(out,'w',zipfile.ZIP_DEFLATED,compresslevel=7) as zip_out:
        for path in sorted(files):
            assert not path.is_symlink() and path.resolve().is_relative_to(REPO),path
            zip_out.write(path,'ZZZvpn/'+path.relative_to(REPO).as_posix())
    with zipfile.ZipFile(out) as packaged:
        assert packaged.testzip() is None
        for path in files:
            assert packaged.read('ZZZvpn/'+path.relative_to(REPO).as_posix())==path.read_bytes()


def export(dist,reference=None):
    dist=dist.resolve()
    for case in sorted((HERE/'cases').glob('*.txt')):
        verify(case,OUT/case.stem)
    binary=(dist/'ZZZvpn.exe').read_bytes()
    assert binary[:2]==b'MZ' and (dist/'ZZZvpn-Setup.exe').is_file()
    for text in ['⚡️ Север','🇩🇪 Frankfurt','Сценарии проверки','ДЕМО','Демонстрационный каталог','check.log','sequence.txt']:
        assert text.encode('utf-8') not in binary,text
    assert b'client-fingerprint' in binary
    for f in (REPO/'crates/core/tests/fixtures/routing').rglob('*.dat'):
        assert f.read_bytes()[:8192] not in binary
    for name in ('ASSETS.md','README.md','TESTING.md','COMPLIANCE.md','CHANGES.md','BUTTONS.md','DESIGN.md'):
        shutil.copyfile(REPO/name,dist/name)
    if reference is not None:
        from compare_reference import compare
        compare(reference,dist/'Comparison')
    if not (dist/'Comparison'/'index.html').is_file():
        raise ValueError("Provide the original portrait with --reference")
    render_gallery(dist)
    source_zip(dist)
    def digest(path):
        with path.open('rb') as f:
            return hashlib.file_digest(f,'sha256').hexdigest()
    files=sorted(f for f in dist.rglob('*') if f.is_file() and f.name!='SHA256SUMS.txt')
    sums=dist/'SHA256SUMS.txt'
    sums.write_text(''.join(f'{digest(f)}  {f.relative_to(dist).as_posix()}\n' for f in files),encoding='utf-8')
    print(len(files),'artifacts verified and hashed')


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('dist',type=Path)
    parser.add_argument('--reference',type=Path)
    args=parser.parse_args()
    export(args.dist,args.reference)
