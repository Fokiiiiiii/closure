# Messages shared by every module. Module specific text lives in each module's own catalog.
error-invalid = Недопустимый запрос: { $detail }
error-capability-denied = Эта функция не разрешена для этого модуля.
error-forbidden = У меня нет прав на это действие.
error-hierarchy = Не могу этого сделать из-за иерархии ролей. Моя высшая роль должна быть выше высшей роли цели.
error-not-found = Не удалось это найти. Возможно, это было удалено.
error-dm-closed = Этот пользователь не принимает от меня личные сообщения.
error-dm-components-not-routable = ЛС, возможно, было отправлено, но не удалось сохранить маршруты его кнопок. Не повторяйте попытку, иначе ЛС может прийти дважды.
error-dm-component-invalid = Эта кнопка в ЛС недействительна или устарела.
error-not-in-voice = Этот участник не находится в голосовом канале.
error-rate-limited = Discord ограничивает частоту моих запросов. Повторите попытку чуть позже.
error-transient = У Discord сейчас проблемы. Повторите попытку чуть позже.
error-fatal = Что-то пошло не так при обращении к Discord.
error-internal = С моей стороны что-то пошло не так. Инцидент записан в журнал.
error-module-disabled = Эта функция выключена на этом сервере. Администратор сервера может включить её в настройках.
error-command-failed = При выполнении команды что-то пошло не так. Повторите попытку позже.
error-not-set-up = Эта команда неправильно настроена на этом сервере. Попросите администратора проверить настройки модуля.
error-busy = Бот занят предыдущим запросом. Повторите попытку через минуту.

# Replies of the module SDK (closure-sdk).
sdk-done = Готово.
sdk-not-yours = Это не для вас.
sdk-gone = Это больше недоступно.
sdk-permission-level = Вам нельзя делать это здесь. Нужен уровень { $required }, а у вас уровень { $actual }.
sdk-permission-denied = Вам нельзя делать это здесь.
sdk-cooldown = Повторите попытку { $retry }.
sdk-bad-argument = Значение `{ $option }` отсутствует или недопустимо.
sdk-unit-day = { $n ->
    [one] { $n } день
    [few] { $n } дня
   *[many] { $n } дней
    [other] { $n } дня
}
sdk-unit-hour = { $n ->
    [one] { $n } час
    [few] { $n } часа
   *[many] { $n } часов
    [other] { $n } часа
}
sdk-unit-minute = { $n ->
    [one] { $n } минута
    [few] { $n } минуты
   *[many] { $n } минут
    [other] { $n } минуты
}
sdk-unit-second = { $n ->
    [one] { $n } секунда
    [few] { $n } секунды
   *[many] { $n } секунд
    [other] { $n } секунды
}
sdk-duration-none = меньше секунды
sdk-target-self = Нельзя сделать это с самим собой.
sdk-target-bot = Нельзя сделать это с ботом.
sdk-target-owner = Нельзя сделать это с владельцем сервера.
sdk-target-higher = Нельзя сделать это с тем, чья высшая роль не ниже вашей.

# The moderation log, posted to the log channel of a server (closure-sdk `modlog`).
modlog-title = Случай #{ $number } · { $kind }
modlog-kind-warn = Предупреждение
modlog-kind-timeout = Тайм-аут
modlog-kind-untimeout = Тайм-аут снят
modlog-kind-vcmute = Голосовой мут
modlog-kind-vcunmute = Голосовой мут снят
modlog-kind-kick = Кик
modlog-kind-ban = Бан
modlog-kind-unban = Разбан
modlog-kind-note = Заметка
modlog-target = Цель
modlog-moderator = Модератор
modlog-reason = Причина
modlog-no-reason = Причина не указана
modlog-expires = Истекает
modlog-revoked = Отменено
modlog-revoked-by = { $who }, { $when }

# Punishments the SDK gives (closure-sdk `punish`): the direct messages, the notes and the errors.
punish-dm-warned = Вы получили предупреждение на сервере. Причина: { $reason } (Активных предупреждений: { $active })
punish-dm-kicked = Вас выгнали с сервера. Причина: { $reason }
punish-dm-timed-out = Вы получили тайм-аут на сервере до { $until }. Причина: { $reason }
punish-dm-banned = Вас забанили на сервере. Причина: { $reason }
punish-dm-banned-for = Вас забанили на сервере до { $until }. Причина: { $reason }
punish-dm-voice-muted = Вам отключили микрофон в голосовых каналах сервера. Причина: { $reason }
punish-dm-voice-muted-for = Вам отключили микрофон в голосовых каналах сервера до { $until }. Причина: { $reason }
punish-dm-not-delivered = (Не удалось доставить личное сообщение.)
punish-reason-none = причина не указана
punish-timeout-no-timer = Тайм-аут не закончится сам: не удалось установить его таймер.
punish-ban-no-timer = Бан не закончится сам: не удалось установить его таймер.
punish-vc-no-timer = Голосовой мут не закончится сам: не удалось установить его таймер.
punish-timeout-too-long = Discord допускает тайм-аут не более 28 дней.
punish-timeout-role-missing = Для тайм-аутов через роль нужна роль: укажите timeout_role в настройках модерации.
punish-role-forbidden = Бот не может выдать роль для этого наказания. Проверьте, что у него есть право «Управлять ролями» и его высшая роль выше выделенной роли.
punish-role-unavailable = Не удалось подготовить роль для этого наказания. Проверьте, что у бота есть права «Управлять ролями» и «Управлять каналами», и повторите попытку.
punish-roles-not-stripped = Не удалось снять часть ролей участника (ролей: { $count }), поэтому они у него остаются.
role-created-reason = Closure создал роль, которую выдают ограничения.
restriction-audit = Closure вернул или снял роли ограничения { $role } ({ $what }).
restriction-sync-reason = Closure настроил права каналов для роли { $role }.
restriction-sync-done = Настройка каналов для роли ограничения завершена: не удалось настроить каналов: { $skipped }; каналов, где другой роли или участнику разрешено говорить: { $allowed }; не проверено каналов: { $unchecked }.
punish-voice-role-missing = Для голосовых мутов через роль нужна роль: укажите voice_mute_role в настройках модерации.
punish-ban-delete-days-range = Количество дней удаляемых сообщений — от 0 до 7.
sdk-expired = Срок действия истёк, используйте команду снова.
reason-removed-by-case = снято случаем #{ $case }
reason-unbanned-by-case = разбан по случаю #{ $case }
reason-ban-ran-out = срок бана истёк
reason-ban-of-case-ran-out = срок бана по случаю #{ $case } истёк
reason-timeout-of-case-ran-out = срок тайм-аута по случаю #{ $case } истёк
span-not-understood = Неизвестное время (например, 1h, tomorrow 18:00).
span-past = Это время уже прошло ({ $zone }).
span-too-far = Это более чем через десять лет ({ $zone }).
text-command-usage = Использование: { $usage }
text-command-forms = Формы недоступны для текстовых команд. Используйте слеш-команду.
config-timezone = Часовой пояс для даты, введённой без пояса: UTC, Z, смещение вроде UTC+9, UTC+09:00, UTC-5, +09:00 или -0500, либо фиксированный пояс, например Asia/Tokyo. Пояса с переходом на летнее время не принимаются; используйте фиксированное смещение.
config-prefix = Префикс текстовых команд, от 1 до 10 символов без пробелов. Если не задан, текстовые команды выключены.
config-delete-after = Через сколько секунд сообщение удаляется, от 1 до 86400. Если не задано, оно сохраняется.
config-emoji = Эмодзи Unicode или пользовательский в виде <:name:id> или <a:name:id>. Пустая строка означает без эмодзи.
config-language = Язык сообщений бота; `auto` следует языку сообщества сервера.
config-document = Настройки, отличающиеся от значений по умолчанию.
config-version = Версия схемы конфигурации; опускается для текущей версии.
config-preset = Значения по умолчанию под размер сервера; каждую настройку всё равно можно переопределить.
config-log-channel = Канал, куда бот публикует журнал модерации.
config-log-webhook = Именованный вебхук для журналов.
config-moderator-roles = Роли, участники с которыми могут использовать команды модерации.
config-modules = Настройки отдельных модулей по их id.
config-replies = Кто видит ответы команд модуля: "private" — только тот, кто использовал команду, "public" — все в канале. Если не задано: как выбрал модуль.
config-texts = Заменяет тексты модуля по id сообщения; вместо {"{"}name{"}"} подставляется аргумент с этим именем. Пустое или нетекстовое значение оставляет текст по умолчанию.
replay-direct-message = ЛС для { $user }
role-name-timeout = Мут
role-name-voice = Голосовой мут
role-name-quarantine = Карантин
role-updated-reason = Closure обновил роль, которую выдают ограничения.
ticket-notification-gallery-approved = Ваша заявка в галерею «{ $title }» одобрена.
ticket-notification-gallery-rejected = Ваша заявка в галерею «{ $title }» отклонена.
ticket-notification-review-reason = Причина решения: { $reason }
ticket-notification-email-quota-exceeded = Недавно было запрошено слишком много писем для подтверждения. Повторите попытку позже.
ticket-notification-email-verification-subject = Подтвердите адрес электронной почты
ticket-notification-email-verification-body = Ваш код подтверждения: { $code}. Он действует 15 минут.
