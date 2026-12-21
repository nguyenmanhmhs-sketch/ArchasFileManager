<p align="center"><img src="crates/app/assets/brand/arke.svg" width="96" alt="Логотип ArchasFileManager"></p>

<h1 align="center">ArchasFileManager</h1>

<p align="center"><b>Проводник для Windows, который никогда не зависает.</b><br>
Отрисовка на GPU, написан на Rust, один небольшой exe.</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-c2410c" alt="Windows 10 и 11">
  <a href="#предварительная-версия-для-linux"><img src="https://img.shields.io/badge/Linux-beta-c2410c" alt="Linux (бета)"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-c2410c" alt="AGPL-3.0"></a>
</p>

<p align="center">
  <a href="https://trendshift.io/repositories/358399"><picture><source media="(prefers-color-scheme: dark)" srcset="https://trendshift.io/api/badge/trendshift/repositories/358399/daily?language=Rust&theme=dark"><img src="https://trendshift.io/api/badge/trendshift/repositories/358399/daily?language=Rust" width="250" height="55" alt="Trendshift: репозиторий дня № 1 на Rust"></picture></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <b>Русский</b> · <a href="README.fr.md">Français</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/hero-dark.webp">
  <img src=".github/assets/hero.webp" alt="ArchasFileManager показывает папку с областью просмотра и контекстным меню">
</picture>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>0,2 с</h3>20 000 файлов в Корзину<br><sub>Проводник: 47 с</sub></td>
    <td align="center" width="25%"><h3>0,7 с</h3>чтобы открыть папку со 100 000 файлов<br><sub>Проводник: 2–3 с</sub></td>
    <td align="center" width="25%"><h3>10 с</h3>чтобы проиндексировать диск с 4 миллионами файлов<br><sub>Everything: 21 с</sub></td>
    <td align="center" width="25%"><h3>0</h3>телеметрии, учетных записей<br>и рекламы<br><sub>бесплатно, с открытым кодом</sub></td>
  </tr>
</table>

## Почему ArchasFileManager

- **Он остается отзывчивым.** Построение списка, сортировка, эскизы, поиск и файловые операции
  выполняются вне потока интерфейса. Недоступная сетевая папка или папка со 100 000 файлов не
  мешает прокручивать, печатать и переключать вкладки.
- **Он мгновенно находит что угодно.** ArchasFileManager ведет индекс имен файлов на ваших локальных дисках,
  актуальный уже в момент открытия.
- **Он создан для работы со многими папками одновременно.** Вкладки на вертикальной боковой панели,
  рабочие области и две панели, которые синхронно перемещаются или сравнивают содержимое.
- **Он бережно относится к вашей системе.** В Windows ничего не меняется, пока вы сами не попросите
  ([что может измениться и как это отменить](docs/system-changes.md), на английском). Расширения
  оболочки других программ работают в отдельном процессе, поэтому ошибка в одном из них не обрушит
  Arke.

Если ArchasFileManager вам полезен, звезда ⭐ на GitHub поможет другим найти его.

## Возможности

<table>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/layout-editor-dark.webp"><img src=".github/assets/layout-editor.webp" alt="Кнопка «Удалить» перетаскивается с панели инструментов в корзину редактора макета"></picture><br><b>Редактор макета</b><br>Перетаскивайте кнопки панели инструментов и разделы боковой панели прямо в окне, а то, чем не пользуетесь, скрывайте.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/photos-dark.webp"><img src=".github/assets/photos.webp" alt="Прокрутка вида «Фото», рядом месяцы и годы"></picture><br><b>Вид «Фото»</b><br>Изображения в их собственных пропорциях, без обрезки, рядом месяцы и годы.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/split-view-dark.webp"><img src=".github/assets/split-view.webp" alt="Вкладка, разделенная на две панели: слева таблица, справа значки"></picture><br><b>Две панели</b><br>Две панели во вкладке, которые синхронно перемещаются или сравнивают содержимое.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/quick-look-dark.webp"><img src=".github/assets/quick-look.webp" alt="Быстрый просмотр показывает файл Markdown"></picture><br><b>Быстрый просмотр</b><br>Пробел показывает изображения, файлы RAW с камер, PDF, Office, Markdown, код, архивы, видео и аудио.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/context-menu-dark.webp"><img src=".github/assets/context-menu.webp" alt="Контекстное меню ArchasFileManager"></picture><br><b>Быстрое контекстное меню</b><br>Собственное меню ArchasFileManager; полное меню Windows — в один щелчок.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/themes-dark.webp"><img src=".github/assets/themes.webp" alt="Параметры темы и цвета выделения, светлая и темная"></picture><br><b>Ваши цвета</b><br>Светлая, темная и темно-серая темы, цвета выделения, а также оттенок или изображение фона.</td>
  </tr>
</table>

- **Поиск**: прямо по мере ввода, в папке или на всем компьютере, с фильтрами по типу, размеру и
  дате и поиском внутри файлов ([синтаксис поиска](docs/search.md), на английском).
- **Представления**: таблица, список, значки, столбцы и фотографии. Каждая папка помнит свое
  представление, сортировку, группировку и столбцы.
- **Файлы**: операции, которые можно приостанавливать по одной, отмена и повтор действий, пакетное
  переименование и полка для сбора файлов.
- **Расположения**: сетевые папки, которые быстро выдают ошибку, если сервер не в сети, и принимают
  много мелких файлов одновременно, состояние OneDrive, телефоны, SFTP и WebDAV (экспериментально), а также архивы zip, 7z, tar и RAR.
- **Windows**: по желанию открывает папки вместо Проводника, а сценарии и лаунчеры могут
  взаимодействовать с ним ([интеграция](docs/integration.md), на английском).
- **Клавиатура и средства чтения с экрана**: все доступно с клавиатуры, любое сочетание клавиш можно
  изменить ([руководство по клавиатуре](docs/keyboard.md), на английском), а со средствами чтения с
  экрана ArchasFileManager работает (проверено с NVDA).

[Все возможности](docs/features.md) (на английском) · [Журнал изменений](CHANGELOG.md)

## Производительность

<p align="center"><img src=".github/assets/responsive.gif" alt="ArchasFileManager открывает папку со 100 000 файлов, одновременно прокручивает, пересортировывает и фильтрует ее, а затем меньше чем за секунду сообщает, что сервер не в сети, пока просмотр продолжается (в реальном времени)"></p>

<table>
  <tr>
    <td width="50%" valign="top"><img src=".github/assets/search-compare.gif" alt="Поиск одного файла по всему диску C: в Проводнике, Files и ArchasFileManager (скорость 3×; таймер показывает реальные секунды)"><br>Поиск одного файла на C: в Проводнике, Files и ArchasFileManager</td>
    <td width="50%" valign="top"><img src=".github/assets/delete-compare.gif" alt="Отправка одной и той же папки с 20 000 файлов (2,48 ГБ) в корзину: ArchasFileManager за 0,2 с, Проводник за 47,3 с, затем восстановление из корзины (скорость 5×; таймеры показывают реальные секунды)"><br>20 000 файлов в корзину в ArchasFileManager и в Проводнике</td>
  </tr>
</table>

| | ArchasFileManager | Для сравнения |
| --- | --- | --- |
| Построить индекс всего диска с нуля (около 4 миллионов файлов) | около 10 с, затем около 130 МБ памяти | Everything 1.4.1: 21 с, около 400 МБ |
| Найти один файл где угодно на C: | результаты появляются по мере ввода | Files 4.3: около 26 с · Проводник: нет результата за 30 с* |
| Открыть папку со 100 000 файлов | около 0,7 с, 128 МБ | File Pilot 0.8.5: 1,0–1,4 с, 563 МБ · Проводник: 2–3 с |
| Отправить 20 000 файлов (2,48 ГБ) в корзину | 0,2 с | Проводник: 47,3 с |

\* Вне папок, которые индексирует поиск Windows; внутри них Проводник находит файлы намного быстрее.
[Как это измерялось](docs/benchmarks.md) (на английском)

## Установка

Обе загрузки — один и тот же ArchasFileManager, с теми же возможностями и обновлениями:

- **Установщик**: добавляет ArchasFileManager в меню «Пуск» и в Параметры › Приложения, для вашей учетной записи
  без разрешения администратора или для всех пользователей.
- **Портативная версия**: один exe, который запускается из любой папки. Параметры › О программе и
  обновления › **Удалить ArchasFileManager с этого компьютера** удаляет его.

Через [Scoop](https://scoop.sh), который потом сам обновляет ArchasFileManager:

ArchasFileManager проверяет GitHub на наличие новой версии примерно раз в час и устанавливает только файлы,
подписанные его собственным ключом. Для exe нет подписи кода Windows, поэтому при первом запуске
SmartScreen может запросить подтверждение.

### Предварительная версия для Linux

ArchasFileManager работает и в Linux, пока как предварительная версия, которая выходит вместе с кандидатами в релизы
(RC): X11 и Wayland, x86_64 и ARM64. Эта команда устанавливает его в домашнюю папку, без root:

[Пакеты, дистрибутивы и что уже работает](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager/issues/65) (на английском)

## Вопросы и ответы

<details>
<summary><b>Затрагивает ли меня AGPL, если я просто пользуюсь программой дома или на работе?</b></summary>

Нет. Лицензия накладывает обязательства только тогда, когда вы распространяете измененный ArchasFileManager (или
предоставляете его по сети); использование, в том числе внутри компании, никаких обязательств не
налагает.

</details>

<details>
<summary><b>Что он меняет в моей системе и как это убрать?</b></summary>

Ничего, пока вы сами не попросите. Установщик, дополнительная служба поиска и дополнительный
параметр «Открывать папки в ArchasFileManager» пишут в реестр, и каждое из этих изменений отменяется, когда вы
удаляете ArchasFileManager или отключаете параметр. В документе
[What ArchasFileManager changes on your system](docs/system-changes.md) (на английском) перечислены все ключи и
файлы. Параметры › О программе и обновления › **Удалить ArchasFileManager с этого компьютера** удаляет все.

</details>

<details>
<summary><b>Почему SmartScreen или мой антивирус предупреждает об этом?</b></summary>

Для exe нет подписи кода, а у нового неподписанного exe нет репутации в SmartScreen. К каждому
выпуску прилагаются контрольные суммы SHA-256 и результат проверки в VirusTotal, команда
`SHA-256` подтверждает, что exe собран рабочим
процессом выпуска этого репозитория, а собрать ArchasFileManager можно и самостоятельно из исходного кода.

Некоторые антивирусы блокируют каждую новую версию, пока вы ее не разрешите. Если антивирус
останавливает новую версию после обновления, ArchasFileManager возвращает прежнюю версию и сообщает об этом;
разрешите `arke.exe` и обновитесь снова.

</details>

<details>
<summary><b>Будет ли версия для Linux или macOS?</b></summary>

Для Linux есть [предварительная версия](#предварительная-версия-для-linux). Версия для macOS будет
позже: первое исследование показало, что ArchasFileManager может там работать, но сроков пока нет
([текущее состояние](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager/discussions/1314)).

</details>

## Чего ArchasFileManager делать не будет

Эти просьбы возникают часто, и ответ на них определен; [причины и чем пользоваться
вместо этого](docs/what-arke-wont-do.md) (на английском).

- **Плагины, работающие внутри Arke.** Другие программы работают с ним через
  [API интеграции](docs/integration.md).
- **Внедрение кода в другие программы по умолчанию.** Без него не заменить их диалоги «Открыть» и
  «Сохранить»; [текущее состояние](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager/discussions/1288).
- **Самостоятельный запуск от имени администратора.** Разрешение запрашивает только та операция,
  которой оно нужно.
- **Особая поддержка отдельной программы.**
- **Доступ к сети, о котором вы не просили**, и телеметрия.
- **Веб-браузер** внутри Arke.
- **Параметр на каждое предпочтение** и **все, что замедляет Arke.**
- **Pull request** — примерно до версии 1.0.

## Обратная связь

**Параметры › О программе и обновления › Сообщить о проблеме** заполняет задачу вашими версиями,
основными параметрами и последними строками журнала, удаляя из них вашу учетную запись, а также
имена компьютера, серверов и файлов. Еще в нем указано, как установлен ArchasFileManager (имена папок скрыты), и
сколько памяти он занимает, какие антивирусы видит «Безопасность Windows» и включены ли они,
антивирусные фильтры файловой системы, а для каждого диска — тип, файловая система, Dev Drive,
блокировка BitLocker и свободное место (метки скрыты). Перед отправкой вы видите точный текст.
Если ArchasFileManager не запускается, журнал находится в
`%LOCALAPPDATA%\Arke\arke.log`. Идеи и правки формулировок тоже приветствуются в виде
[задач](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager/issues).

## Поддержать ArchasFileManager

ArchasFileManager бесплатен, его код открыт, платной версии нет, и все функции доступны всем. Если хотите сказать
спасибо, это можно сделать на [Ko-fi](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager) или на
[爱发电 (Afdian)](https://github.com/nguyenmanhmhs-sketch/ArchasFileManager), где принимают WeChat Pay и Alipay.
Деньги идут только на ИИ-инструменты для разработки ArchasFileManager и на компьютеры для тестирования. Они ничего не
открывают, и не поддерживать деньгами совершенно нормально.

## Сборка из исходного кода

Нужны Windows 10 или 11, инструменты сборки MSVC и rustup.

```bash
cargo arke                     # run
cargo nextest run --workspace  # tests
```

В [CONTRIBUTING.md](CONTRIBUTING.md) (на английском) описаны соглашения и процесс выпуска, в
[docs/architecture.md](docs/architecture.md) (на английском) — устройство кода.

## Политика подписи кода

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/) (бесплатная подпись кода от SignPath.io, сертификат
выдан SignPath Foundation). Коммиты, ревью и утверждение: [nguyenmanhmhs-sketch](https://github.com/nguyenmanhmhs-sketch).
Подписываются только exe, собранные процессом выпуска этого репозитория на GitHub Actions из коммита
с тегом, и каждый выпуск перед подписью утверждается вручную.

## Конфиденциальность

ArchasFileManager не собирает и не отправляет никаких данных о вас или ваших файлах. Он выходит в сеть только
для проверки новой версии на GitHub (можно отключить), для ее скачивания и для доступа к сетевым
расположениям, которые вы открываете сами
([подробности](docs/system-changes.md#network-access), на английском).

## Благодарности

ArchasFileManager построен на [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), UI-фреймворке
редактора Zed. Синтаксис поиска следует [Everything](https://www.voidtools.com/), внешний вид многим
обязан приложению [Files](https://files.community/), а боковая панель вкладок — поклон браузеру Arc.
Спасибо сообществу [LINUX DO](https://linux.do).

ArchasFileManager стал приложением недели в [Windows Weekly 1013](https://twit.tv/shows/windows-weekly/episodes/1013).
О нем писали [Thurrott](https://www.thurrott.com/windows/windows-11/344630/tip-get-this-free-rust-based-file-explorer-replacement),
[Neowin](https://www.neowin.net/news/all-new-windows-11-file-explorer-shows-insane-speed-feats-vs-official-microsoft-app/),
[Wccftech](https://wccftech.com/this-free-rust-based-windows-11-file-explorer-alternative-sends-20000-files-to-the-recycle-bin-in-just-0-2-seconds-over-200x-faster-than-microsofts-own/),
[Mado no Mori](https://forest.watch.impress.co.jp/docs/review/2163895.html) (на японском),
[WinFuture](https://winfuture.de/news,163197.html) (на немецком),
[IT-Connect](https://www.it-connect.fr/arke-alternative-explorateur-fichiers-windows/) (на французском) и
[техническая рассылка Жуаня Ифэна №420](https://www.ruanyifeng.com/blog/2026/11/weekly-issue-420.html) (на
китайском). ArchasFileManager включен в [awesome-rust](https://github.com/rust-unofficial/awesome-rust),
[awesome-gpui](https://github.com/zed-industries/awesome-gpui) и
[AlternativeTo](https://alternativeto.net/software/arke/about/).

## Название

В греческой мифологии Арка (ArchasFileManager) — сестра-близнец Ириды, богини радуги и вестницы богов. Сначала я
хотел назвать программу Iris: быстрая, красивая и всегда переносит что-то с места на место. Но Ириду и
так все знают. У Арки тоже были сияющие крылья, пока она не встала на сторону титанов и Зевс не отнял
их. Говорят, что она — вторая, более бледная радуга рядом с радугой сестры: поищите ее, когда в
следующий раз увидите двойную. Название — еще и дань уважения браузеру Arc.

## Лицензия

[AGPL-3.0](LICENSE). Уведомления о сторонних компонентах находятся в
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), а тексты лицензий зависимостей — в
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

Copyright © 2026 Koimsurai ([NOTICE](NOTICE))
