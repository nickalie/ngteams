//! The app area's words (see the parent module).

pub const WORDS: &[(&str, &str)] = &[
    // the settings' choices
    ("12-hour", "12-часовой"),
    ("24-hour", "24-часовой"),
    ("Available", "В сети"),
    ("Busy", "Занят"),
    ("Do not disturb", "Не беспокоить"),
    ("Appear away", "Отображать как «Нет на месте»"),
    ("Auto (default)", "Авто (по умолчанию)"),
    ("High", "Высокий"),
    ("Low", "Низкий"),
    (
        "Best for most situations: the app picks the level of noise suppression.",
        "Подходит для большинства ситуаций: приложение само выбирает уровень шумоподавления.",
    ),
    (
        "Suppresses low, steady background noise, such as a computer fan or an air conditioner. Use it to play music \
         for others to hear.",
        "Подавляет слабый постоянный фоновый шум, например шум вентилятора компьютера или кондиционера. Используйте \
         этот режим, чтобы другие слышали воспроизводимую музыку.",
    ),
    (
        "Suppresses all background sound that isn't speech.",
        "Подавляет все фоновые звуки, кроме речи.",
    ),
    (
        "No noise suppression, for a high-fidelity microphone in a quiet place such as a studio.",
        "Без шумоподавления: для высококачественного микрофона в тихом месте, например в студии.",
    ),
    ("Format", "Формат"),
    ("Emoji", "Эмодзи"),
    ("Attach files", "Вложить файлы"),
    ("Loop components", "Компоненты Loop"),
    ("Correct", "Исправить"),
    ("Translate", "Перевести"),
    ("5 seconds (Default)", "5 секунд (по умолчанию)"),
    ("7 seconds", "7 секунд"),
    ("15 seconds", "15 секунд"),
    ("30 seconds", "30 секунд"),
    ("1 minute", "1 минута"),
    ("5 minutes", "5 минут"),
    ("Bottom right", "Справа внизу"),
    ("Top right", "Справа вверху"),
    ("Bottom left", "Слева внизу"),
    ("Top left", "Слева вверху"),
    ("Comfy", "Обычный"),
    ("Compact", "Компактный"),
    // the sounds' events
    ("New messages", "Новые сообщения"),
    ("Mentions of you", "Упоминания вас"),
    ("Channel posts", "Публикации в каналах"),
    ("Missed calls", "Пропущенные звонки"),
    ("Incoming calls", "Входящие звонки"),
    ("Calling someone", "Исходящий звонок"),
    ("You join a call", "Вы присоединяетесь к звонку"),
    ("A call ends", "Звонок завершается"),
    ("Call connection lost", "Соединение со звонком потеряно"),
    ("Call connection back", "Соединение со звонком восстановлено"),
    ("Someone joins", "Кто-то присоединяется"),
    ("Someone leaves", "Кто-то выходит"),
    ("Requests to join", "Запросы на присоединение"),
    ("You are put on hold", "Ваш звонок поставлен на удержание"),
    ("Your call resumes", "Ваш звонок возобновляется"),
    ("Recording starts", "Запись начинается"),
    ("Recording stops", "Запись останавливается"),
    ("Someone shares a screen", "Кто-то демонстрирует экран"),
    ("Someone stops sharing", "Кто-то прекращает демонстрацию"),
    ("Someone raises a hand", "Кто-то поднимает руку"),
    ("Someone reacts in a call", "Кто-то реагирует в звонке"),
    ("You mute", "Вы отключаете звук"),
    ("You unmute", "Вы включаете звук"),
    // the AI tools, as a sentence names them
    ("Claude Code", "Claude Code"),
    ("The Codex CLI", "Codex CLI"),
    ("The Anthropic API", "API Anthropic"),
    ("The OpenAI API", "API OpenAI"),
    ("The OpenAI-compatible API", "API, совместимый с OpenAI"),
    ("the API's server", "сервер API"),
    // the settings file's problems
    (
        "the settings file {0} can't be read ({1}): the defaults are used",
        "не удается прочитать файл параметров {0} ({1}): используются значения по умолчанию",
    ),
    (
        "the settings file's `{0}` is {1}: its default is kept",
        "в файле параметров `{0}`: {1}; используется значение по умолчанию",
    ),
    (
        "the settings file's `{0}` isn't a setting: it is ignored",
        "`{0}` в файле параметров не является параметром и пропускается",
    ),
    (
        "the settings can't be saved to {0} ({1}): they hold until the app quits",
        "не удается сохранить параметры в {0} ({1}): они действуют до выхода из приложения",
    ),
    ("it isn't valid TOML", "это недопустимый TOML"),
    ("it isn't a file", "это не файл"),
    ("it is too large", "он слишком большой"),
    ("not true or false", "не true и не false"),
    ("not a chat id", "не ИД чата"),
    ("not an account's MRI", "не MRI учетной записи"),
    ("not a language's name", "не название языка"),
    ("not a theme this app knows", "не известная приложению тема"),
    ("not a font's name", "не название шрифта"),
    ("not a device's name", "не название устройства"),
    ("not a status this app knows", "не известное приложению состояние"),
    ("not a list of button names", "не список названий кнопок"),
    (
        "not a language captions are translated into",
        "не язык, на который переводятся субтитры",
    ),
    (
        "not a whole number of pixels from 10 to 24",
        "не целое число пикселей от 10 до 24",
    ),
    (
        "not a whole number of minutes from 1 to 240",
        "не целое число минут от 1 до 240",
    ),
    (
        "not a whole percentage from 0 to 100",
        "не целое число процентов от 0 до 100",
    ),
    (
        "not one of waiting, confirmed",
        "не одно из значений waiting, confirmed",
    ),
    (
        "not one of error, warn, info, debug",
        "не одно из значений error, warn, info, debug",
    ),
    ("not one of system, en, ru", "не одно из значений system, en, ru"),
    (
        "not one of system, 12-hour, 24-hour",
        "не одно из значений system, 12-hour, 24-hour",
    ),
    (
        "not one of 5s, 7s, 15s, 30s, 1m, 5m",
        "не одно из значений 5s, 7s, 15s, 30s, 1m, 5m",
    ),
    (
        "not one of bottom-right, top-right, bottom-left, top-left",
        "не одно из значений bottom-right, top-right, bottom-left, top-left",
    ),
    ("not one of comfy, compact", "не одно из значений comfy, compact"),
    (
        "not a table of accounts, each with a chat id and a status this app knows",
        "не таблица учетных записей, у каждой из которых есть ИД чата и известное приложению состояние",
    ),
    (
        "not a table of accounts, each with lists of button names",
        "не таблица учетных записей со списками названий кнопок",
    ),
    (
        "not a table of accounts, each with a height in px",
        "не таблица учетных записей с высотой в пикселях",
    ),
    (
        "not a table of accounts, each with one of auto, high, low, off",
        "не таблица учетных записей, у каждой из которых одно из значений auto, high, low, off",
    ),
    (
        "not a table of events, each with on, a volume from 0 to 100 and a sound",
        "не таблица событий, у каждого из которых есть on, громкость от 0 до 100 и звук",
    ),
    (
        "not a sound pack: builtin/<a pack of the app's> or added/<an id>",
        "не набор звуков: builtin/<набор приложения> или added/<ИД>",
    ),
    (
        "not a provider (automatic, claude, codex or an AI provider's id) or a table of a provider and a model",
        "не поставщик (automatic, claude, codex или ИД поставщика ИИ) и не таблица из поставщика и модели",
    ),
    (
        "an entry is not a provider (id, kind, name, enabled, base_url, model, key) or repeats one",
        "запись не является поставщиком (id, kind, name, enabled, base_url, model, key) или повторяет другую",
    ),
    (
        "not one of none, blur, stock/<a picture of the app's>, added/<a picture's file name>",
        "не одно из значений none, blur, stock/<изображение приложения>, added/<имя файла изображения>",
    ),
    (
        "not a list of calendars, each with an account, an address and a name",
        "не список календарей, у каждого из которых есть учетная запись, адрес и имя",
    ),
    (
        "not a list of chats, each with an account, a chat id and a language chats are translated into",
        "не список чатов, у каждого из которых есть учетная запись, ИД чата и язык перевода",
    ),
    // an own server's users and apps
    (
        "This is the server's only administrator. Make another user an administrator first.",
        "Это единственный администратор сервера. Сначала назначьте администратором другого пользователя.",
    ),
    (
        "Another user already has this user name.",
        "Это имя пользователя уже занято.",
    ),
    (
        "Enter a user name like name@example.com.",
        "Введите имя пользователя в формате name@example.com.",
    ),
    (
        "Enter a display name of at most 256 characters.",
        "Введите отображаемое имя длиной не более 256 символов.",
    ),
    (
        "Use a password of at least 8 characters.",
        "Пароль должен содержать не менее 8 символов.",
    ),
    ("This user no longer exists.", "Этот пользователь больше не существует."),
    (
        "You're no longer an administrator of this server.",
        "Вы больше не администратор этого сервера.",
    ),
    (
        "You're signed out of this server. Sign in again to manage users.",
        "Вы вышли с этого сервера. Войдите снова, чтобы управлять пользователями.",
    ),
    (
        "The server is busy. Wait a moment, then try again.",
        "Сервер занят. Подождите немного и повторите попытку.",
    ),
    (
        "The server can't be reached. Check your connection, then try again.",
        "Не удается подключиться к серверу. Проверьте подключение и повторите попытку.",
    ),
    (
        "The server couldn't do this. Try again.",
        "Серверу не удалось выполнить это действие. Повторите попытку.",
    ),
    (
        "This server doesn't serve apps.",
        "Этот сервер не поддерживает приложения.",
    ),
    (
        "Enter a name of 1 to 30 characters.",
        "Введите имя длиной от 1 до 30 символов.",
    ),
    (
        "Enter the bot's messaging endpoint as a full https address, like https://bot.example.com/api/messages.",
        "Введите конечную точку обмена сообщениями бота как полный адрес https, например \
         https://bot.example.com/api/messages.",
    ),
    (
        "The server doesn't send to this address. Use a public address, or ask the server's operator to allow the \
         bot's private network.",
        "Сервер не отправляет данные на этот адрес. Используйте общедоступный адрес или попросите оператора сервера \
         разрешить частную сеть бота.",
    ),
    (
        "This address is a cloud metadata address. The server never sends to it. Use the bot's own address.",
        "Это адрес облачных метаданных. Сервер никогда не отправляет на него данные. Используйте собственный адрес \
         бота.",
    ),
    (
        "Set the bot's messaging endpoint first.",
        "Сначала задайте конечную точку обмена сообщениями бота.",
    ),
    ("Turn the app on first.", "Сначала включите приложение."),
    (
        "This server takes no unsigned bots. Choose Signed, or ask the server's operator to allow them.",
        "Этот сервер не принимает неподписанных ботов. Выберите «С подписью» или попросите оператора сервера \
         разрешить их.",
    ),
    (
        "This isn't a Teams app package the server takes.",
        "Это не пакет приложения Teams, который принимает сервер.",
    ),
    (
        "This app package can't be added: {0}",
        "Не удается добавить этот пакет приложения: {0}",
    ),
    (
        "This app package is too large. A package can be at most 5 MB.",
        "Пакет приложения слишком большой. Размер пакета не может превышать 5 МБ.",
    ),
    (
        "This app is on the server already.",
        "Это приложение уже есть на сервере.",
    ),
    (
        "This package's bot belongs to another app on the server.",
        "Бот из этого пакета принадлежит другому приложению на сервере.",
    ),
    (
        "One of the people chosen is no longer on the server. Choose again.",
        "Одного из выбранных пользователей больше нет на сервере. Выберите снова.",
    ),
    ("This app no longer exists.", "Это приложение больше не существует."),
    ("The file can't be read: {0}", "Не удается прочитать файл: {0}"),
    (
        "You're signed out of this server. Sign in again to manage apps.",
        "Вы вышли с этого сервера. Войдите снова, чтобы управлять приложениями.",
    ),
    // an own server's sign-in
    (
        "The setup code isn't right. Run ngteams-server setup-code on the server for a new one.",
        "Неверный код настройки. Чтобы получить новый, выполните на сервере команду ngteams-server setup-code.",
    ),
    (
        "This server has an administrator now. Sign in with your account.",
        "У этого сервера уже есть администратор. Войдите со своей учетной записью.",
    ),
    (
        "The user name or password isn't right.",
        "Неверное имя пользователя или пароль.",
    ),
    (
        "Choose a password that isn't the current one.",
        "Выберите пароль, отличный от текущего.",
    ),
    (
        "Too many attempts: wait a few minutes, then try again.",
        "Слишком много попыток: подождите несколько минут и повторите попытку.",
    ),
    (
        "Too many attempts: wait a few minutes, then sign in again.",
        "Слишком много попыток: подождите несколько минут и войдите снова.",
    ),
    (
        "{0}'s certificate isn't trusted. If the server has its own certificate authority, enter its file under \
         Certificate authority file.",
        "Сертификат {0} не является доверенным. Если у сервера есть собственный центр сертификации, укажите его файл \
         в поле «Файл центра сертификации».",
    ),
    ("{0} can't be reached.", "Не удается подключиться к {0}."),
    (
        "Your sign-in couldn't be read: {0}",
        "Не удается прочитать данные входа: {0}",
    ),
    (
        "Your new password is set: sign in with it.",
        "Новый пароль установлен: войдите с ним.",
    ),
    (
        "Your password must be changed before you sign in.",
        "Перед входом необходимо сменить пароль.",
    ),
    (
        "An administrator turned off sign-in for this account.",
        "Администратор отключил вход для этой учетной записи.",
    ),
    (
        "The file under Certificate authority file isn't a certificate authority file (PEM). Check the file under \
         Certificate authority file, then sign in again.",
        "Файл в поле «Файл центра сертификации» не является файлом центра сертификации (PEM). Проверьте этот файл и \
         войдите снова.",
    ),
    (
        "{0} can't be reached. Check the address and that the server is running, then sign in again.",
        "Не удается подключиться к {0}. Проверьте адрес и убедитесь, что сервер запущен, затем войдите снова.",
    ),
    (
        "{0}'s certificate isn't trusted. If the server has its own certificate authority, enter its file under \
         Certificate authority file, then sign in again.",
        "Сертификат {0} не является доверенным. Если у сервера есть собственный центр сертификации, укажите его файл \
         в поле «Файл центра сертификации» и войдите снова.",
    ),
    (
        "{0}'s certificate isn't trusted by the certificate authority in {1}. Check the file under Certificate \
         authority file, then sign in again.",
        "Центр сертификации из {1} не доверяет сертификату {0}. Проверьте файл в поле «Файл центра сертификации» и \
         войдите снова.",
    ),
    (
        "{0}'s certificate isn't trusted by the certificate authority in {1} (ca_file in {2}). Check that file, then \
         sign in again.",
        "Центр сертификации из {1} (ca_file в {2}) не доверяет сертификату {0}. Проверьте этот файл и войдите снова.",
    ),
    (
        "{0}'s certificate isn't trusted. For a server with its own certificate authority, add {1} to an [[account]] \
         entry with this user name and server in {2}, then sign in again.",
        "Сертификат {0} не является доверенным. Если у сервера собственный центр сертификации, добавьте {1} в запись \
         [[account]] с этим именем пользователя и сервером в {2} и войдите снова.",
    ),
    (
        "{0} can't be reached. Check that the server is running and that {1} is its certificate authority (ca_file in \
         {2}), then sign in again.",
        "Не удается подключиться к {0}. Убедитесь, что сервер запущен и что {1} — его центр сертификации (ca_file в \
         {2}), затем войдите снова.",
    ),
    (
        "{0} can't be reached. For a server with its own certificate authority, add {1} to an [[account]] entry with \
         this user name and server in {2}, then sign in again.",
        "Не удается подключиться к {0}. Если у сервера собственный центр сертификации, добавьте {1} в запись \
         [[account]] с этим именем пользователя и сервером в {2} и войдите снова.",
    ),
    ("the sign-in stored nothing: {0}", "вход не выполнен: {0}"),
    (
        "the sign-in window refused {0}, your organization's sign-in page: add it to idp_hosts in the [[account]] \
         entry of {1} in {2} (idp_hosts = [\"{0}\"]), then sign in again",
        "окно входа не открыло {0}, страницу входа вашей организации: добавьте ее в idp_hosts записи [[account]] для \
         {1} в {2} (idp_hosts = [\"{0}\"]) и войдите снова",
    ),
    // the app's own windows and menus
    ("Hide ngteams", "Скрыть ngteams"),
    ("Hide Others", "Скрыть остальные"),
    ("Show All", "Показать все"),
    ("Quit ngteams", "Завершить ngteams"),
    ("Minimize", "Свернуть"),
    ("Close Window", "Закрыть окно"),
    ("Add an account", "Добавить учетную запись"),
    ("{0} is added already", "Учетная запись {0} уже добавлена"),
    (
        "sign in again in the window that opened",
        "войдите снова в открывшемся окне",
    ),
    (
        "sign in again in your own Teams (this read-only window never signs in)",
        "войдите снова в своем Teams (это окно только для чтения не выполняет вход)",
    ),
    (
        "an administrator turned off sign-in for this account",
        "администратор отключил вход для этой учетной записи",
    ),
    (
        "{0} is signed in, but {1} doesn't serve chats, so it can't be shown yet.",
        "Учетная запись {0} вошла в систему, но {1} не поддерживает чаты, поэтому ее пока нельзя показать.",
    ),
    // the sign-in window
    ("Sign in to Microsoft Teams", "Вход в Microsoft Teams"),
    ("{0} of {1} MB", "{0} из {1} МБ"),
    (
        "The sign-in window needs WPE WebKit 2.54 or newer: install your distribution's wpewebkit package.",
        "Для окна входа нужен WPE WebKit 2.54 или новее: установите пакет wpewebkit вашего дистрибутива.",
    ),
    (
        "Microsoft's sign-in page needs a web engine this computer doesn't have. It's downloaded once.",
        "Для страницы входа Microsoft нужен веб-движок, которого нет на этом компьютере. Он скачивается один раз.",
    ),
    ("Starting the download", "Начало скачивания"),
    ("The download didn't finish", "Скачивание не завершено"),
    ("Getting sign-in ready", "Подготовка ко входу"),
    (
        "The sign-in page didn't load: {0}",
        "Страница входа не загрузилась: {0}",
    ),
    ("Loading the sign-in page…", "Загрузка страницы входа…"),
    (
        "The sign-in page stopped unexpectedly. Close it and try again.",
        "Страница входа неожиданно остановилась. Закройте ее и повторите попытку.",
    ),
    (
        "The sign-in window could not finish. Close it and try again.",
        "Не удалось завершить вход в окне. Закройте его и повторите попытку.",
    ),
    (
        "The sign-in page could not load ({0} error {1}). Check your connection and try again.",
        "Не удалось загрузить страницу входа (ошибка {0} {1}). Проверьте подключение и повторите попытку.",
    ),
    (
        "Install or repair the Microsoft Edge WebView2 Runtime, then sign in again.",
        "Установите или восстановите среду выполнения Microsoft Edge WebView2 и войдите снова.",
    ),
    (
        "Signing in needs macOS 14 or later",
        "Для входа требуется macOS 14 или более поздней версии",
    ),
    (
        "the sign-in worker and app versions differ; restart ngteams after updating",
        "версии окна входа и приложения различаются; перезапустите ngteams после обновления",
    ),
    (
        "WebView2 overrides prevent protected sign-in; remove custom WebView2 and proxy overrides, then try again",
        "Переопределения WebView2 мешают защищенному входу; удалите пользовательские переопределения WebView2 и \
         прокси, затем повторите попытку",
    ),
    (
        "Windows could not initialize the sign-in window",
        "Windows не удалось инициализировать окно входа",
    ),
    (
        "Windows could not set the sign-in identity",
        "Windows не удалось задать удостоверение окна входа",
    ),
    (
        "Windows could not open the sign-in window",
        "Windows не удалось открыть окно входа",
    ),
    (
        "WebView2 could not open; install or repair the WebView2 Runtime, then try again",
        "Не удалось открыть WebView2; установите или восстановите среду выполнения WebView2 и повторите попытку",
    ),
    (
        "WebView2 could not protect sign-in requests; update its Runtime and try again",
        "WebView2 не удалось защитить запросы входа; обновите среду выполнения и повторите попытку",
    ),
    // the languages messages and captions are translated into, as a picker lists them
    ("Afrikaans", "Африкаанс"),
    ("Albanian", "Албанский"),
    ("Amharic", "Амхарский"),
    ("Arabic", "Арабский"),
    ("Armenian", "Армянский"),
    ("Azerbaijani", "Азербайджанский"),
    ("Basque", "Баскский"),
    ("Belarusian", "Белорусский"),
    ("Bengali", "Бенгальский"),
    ("Bosnian", "Боснийский"),
    ("Bulgarian", "Болгарский"),
    ("Burmese", "Бирманский"),
    ("Catalan", "Каталанский"),
    ("Chinese (Simplified)", "Китайский (упрощенное письмо)"),
    ("Chinese (Traditional)", "Китайский (традиционное письмо)"),
    ("Croatian", "Хорватский"),
    ("Czech", "Чешский"),
    ("Danish", "Датский"),
    ("Dutch", "Нидерландский"),
    ("English", "Английский"),
    ("Esperanto", "Эсперанто"),
    ("Estonian", "Эстонский"),
    ("Filipino", "Филиппинский"),
    ("Finnish", "Финский"),
    ("French", "Французский"),
    ("Galician", "Галисийский"),
    ("Georgian", "Грузинский"),
    ("German", "Немецкий"),
    ("Greek", "Греческий"),
    ("Gujarati", "Гуджарати"),
    ("Hausa", "Хауса"),
    ("Hebrew", "Иврит"),
    ("Hindi", "Хинди"),
    ("Hungarian", "Венгерский"),
    ("Icelandic", "Исландский"),
    ("Indonesian", "Индонезийский"),
    ("Irish", "Ирландский"),
    ("Italian", "Итальянский"),
    ("Japanese", "Японский"),
    ("Kannada", "Каннада"),
    ("Kazakh", "Казахский"),
    ("Khmer", "Кхмерский"),
    ("Korean", "Корейский"),
    ("Kurdish", "Курдский"),
    ("Kyrgyz", "Киргизский"),
    ("Lao", "Лаосский"),
    ("Latin", "Латинский"),
    ("Latvian", "Латышский"),
    ("Lithuanian", "Литовский"),
    ("Luxembourgish", "Люксембургский"),
    ("Macedonian", "Македонский"),
    ("Malay", "Малайский"),
    ("Malayalam", "Малаялам"),
    ("Maltese", "Мальтийский"),
    ("Marathi", "Маратхи"),
    ("Mongolian", "Монгольский"),
    ("Nepali", "Непальский"),
    ("Norwegian", "Норвежский"),
    ("Pashto", "Пушту"),
    ("Persian", "Персидский"),
    ("Polish", "Польский"),
    ("Portuguese (Brazil)", "Португальский (Бразилия)"),
    ("Portuguese (Portugal)", "Португальский (Португалия)"),
    ("Punjabi", "Панджаби"),
    ("Romanian", "Румынский"),
    ("Russian", "Русский"),
    ("Serbian", "Сербский"),
    ("Sinhala", "Сингальский"),
    ("Slovak", "Словацкий"),
    ("Slovenian", "Словенский"),
    ("Somali", "Сомалийский"),
    ("Spanish", "Испанский"),
    ("Swahili", "Суахили"),
    ("Swedish", "Шведский"),
    ("Tajik", "Таджикский"),
    ("Tamil", "Тамильский"),
    ("Telugu", "Телугу"),
    ("Thai", "Тайский"),
    ("Turkish", "Турецкий"),
    ("Turkmen", "Туркменский"),
    ("Ukrainian", "Украинский"),
    ("Urdu", "Урду"),
    ("Uzbek", "Узбекский"),
    ("Vietnamese", "Вьетнамский"),
    ("Welsh", "Валлийский"),
    ("Yiddish", "Идиш"),
    ("Yoruba", "Йоруба"),
    ("Zulu", "Зулу"),
];

/// A count's words (see the parent module's `PLURALS`).
pub const PLURALS: &[(&str, [&str; 3])] = &[];
