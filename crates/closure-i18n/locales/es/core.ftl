# Messages shared by every module. Module specific text lives in each module's own catalog.
error-invalid = Esa solicitud no es válida: { $detail }
error-capability-denied = Esta función no está permitida para ese módulo.
error-forbidden = No tengo permiso para hacer eso.
error-hierarchy = No puedo hacerlo por la jerarquía de roles. Mi rol más alto debe estar por encima del rol más alto del objetivo.
error-not-found = No lo encontré. Es posible que se haya eliminado.
error-dm-closed = Ese usuario no acepta mensajes directos míos.
error-dm-components-not-routable = Puede que el MD se haya enviado, pero no se pudieron guardar las rutas de sus botones. No lo intentes de nuevo o podrías enviar un MD duplicado.
error-dm-component-invalid = Este botón de mensaje directo no es válido o ha caducado.
error-not-in-voice = Ese miembro no está en un canal de voz.
error-rate-limited = Discord está limitando mis solicitudes. Inténtalo de nuevo en breve.
error-transient = Discord tiene problemas en este momento. Inténtalo de nuevo en breve.
error-fatal = Algo salió mal al comunicarme con Discord.
error-internal = Algo salió mal por mi parte. El incidente quedó registrado.
error-module-disabled = Esa función está desactivada en este servidor. Un administrador del servidor puede activarla en la configuración.
error-command-failed = Algo salió mal al ejecutar ese comando. Inténtalo de nuevo más tarde.
error-not-set-up = Este comando no está bien configurado en este servidor. Pide a un administrador que revise la configuración del módulo.
error-busy = El bot está ocupado con una solicitud anterior. Inténtalo de nuevo en un momento.

# Replies of the module SDK (closure-sdk).
sdk-done = Hecho.
sdk-not-yours = Esto no es para ti.
sdk-gone = Esto ya no está disponible.
sdk-permission-level = No puedes hacer eso aquí. Se necesita el nivel { $required } y tú tienes el nivel { $actual }.
sdk-permission-denied = No puedes hacer eso aquí.
sdk-cooldown = Inténtalo de nuevo { $retry }.
sdk-bad-argument = Falta el valor de `{ $option }` o no es válido.
sdk-unit-day = { $n ->
    [one] { $n } día
   *[other] { $n } días
}
sdk-unit-hour = { $n ->
    [one] { $n } hora
   *[other] { $n } horas
}
sdk-unit-minute = { $n ->
    [one] { $n } minuto
   *[other] { $n } minutos
}
sdk-unit-second = { $n ->
    [one] { $n } segundo
   *[other] { $n } segundos
}
sdk-duration-none = menos de un segundo
sdk-target-self = No puedes aplicarte eso a ti.
sdk-target-bot = No puedes hacerle eso a un bot.
sdk-target-owner = No puedes hacerle eso al propietario del servidor.
sdk-target-higher = No puedes hacerle eso a alguien cuyo rol más alto no esté por debajo del tuyo.

# The moderation log, posted to the log channel of a server (closure-sdk `modlog`).
modlog-title = Caso #{ $number } · { $kind }
modlog-kind-warn = Advertencia
modlog-kind-timeout = Aislamiento
modlog-kind-untimeout = Aislamiento retirado
modlog-kind-vcmute = Silencio de voz
modlog-kind-vcunmute = Silencio de voz retirado
modlog-kind-kick = Expulsión
modlog-kind-ban = Baneo
modlog-kind-unban = Desbaneo
modlog-kind-note = Nota
modlog-target = Objetivo
modlog-moderator = Moderador
modlog-reason = Motivo
modlog-no-reason = Sin motivo
modlog-expires = Caduca
modlog-revoked = Revocado
modlog-revoked-by = Por { $who } { $when }

# Punishments the SDK gives (closure-sdk `punish`): the direct messages, the notes and the errors.
punish-dm-warned = Recibiste una advertencia en un servidor. Motivo: { $reason } (Advertencias activas: { $active })
punish-dm-kicked = Te expulsaron de un servidor. Motivo: { $reason }
punish-dm-timed-out = Te aislaron en un servidor hasta { $until }. Motivo: { $reason }
punish-dm-banned = Te banearon de un servidor. Motivo: { $reason }
punish-dm-banned-for = Te banearon de un servidor hasta { $until }. Motivo: { $reason }
punish-dm-voice-muted = Te silenciaron en los canales de voz de un servidor. Motivo: { $reason }
punish-dm-voice-muted-for = Te silenciaron en los canales de voz de un servidor hasta { $until }. Motivo: { $reason }
punish-dm-not-delivered = (No se pudo entregar el mensaje directo.)
punish-reason-none = sin motivo
punish-timeout-no-timer = El aislamiento no terminará por sí solo: no se pudo programar su temporizador.
punish-ban-no-timer = El baneo no terminará por sí solo: no se pudo programar su temporizador.
punish-vc-no-timer = El silencio de voz no terminará por sí solo: no se pudo programar su temporizador.
punish-timeout-too-long = Discord permite un aislamiento de 28 días como máximo.
punish-timeout-role-missing = Los aislamientos por rol necesitan un rol: define timeout_role en la configuración de moderación.
punish-role-forbidden = El bot no puede dar el rol de esta sanción. Comprueba que tenga Gestionar roles y que su rol más alto esté por encima del rol dedicado.
punish-role-unavailable = No se pudo preparar el rol de esta sanción. Comprueba que el bot tenga Gestionar roles y Gestionar canales, y vuelve a intentarlo.
punish-roles-not-stripped = No se pudieron quitar roles del miembro ({ $count }), así que los conserva.
role-created-reason = Closure creó el rol que dan las restricciones.
restriction-audit = Closure devolvió o quitó los roles de una restricción { $role } ({ $what }).
restriction-sync-reason = Closure configuró los permisos de canal del rol { $role }.
restriction-sync-done = Terminó la configuración de canales de un rol de restricción: { $skipped } canales no se pudieron configurar, { $allowed } canales permiten hablar a otro rol o a un miembro y { $unchecked } canales no se revisaron.
punish-voice-role-missing = Los silencios de voz por rol necesitan un rol: define voice_mute_role en la configuración de moderación.
punish-ban-delete-days-range = Los días de mensajes que se eliminan van de 0 a 7.
sdk-expired = Esto ha caducado; usa el comando de nuevo.
reason-removed-by-case = retirado por el caso #{ $case }
reason-unbanned-by-case = desbaneado por el caso #{ $case }
reason-ban-ran-out = el baneo terminó
reason-ban-of-case-ran-out = el baneo del caso #{ $case } terminó
reason-timeout-of-case-ran-out = el aislamiento del caso #{ $case } terminó
span-not-understood = Tiempo desconocido (p. ej., 1h, tomorrow 18:00).
span-past = Esa hora ya pasó ({ $zone }).
span-too-far = Está a más de diez años ({ $zone }).
text-command-usage = Uso: { $usage }
text-command-forms = Los formularios no están disponibles en los comandos de texto. Usa el comando de barra.
config-timezone = La zona de una fecha escrita sin zona: UTC, Z, un desfase como UTC+9, UTC+09:00, UTC-5, +09:00 o -0500, o una zona fija como Asia/Tokyo. Se rechazan las zonas con horario de verano; usa un desfase fijo.
config-prefix = El prefijo de los comandos de texto, de 1 a 10 caracteres sin espacios. Sin definir, los comandos de texto están desactivados.
config-delete-after = Segundos tras los que se elimina el mensaje, de 1 a 86400. Sin definir, se conserva.
config-emoji = Un emoji Unicode, o uno personalizado como <:name:id> o <a:name:id>. Una cadena vacía significa sin emoji.
config-language = Idioma de los mensajes del bot; `auto` sigue el idioma de la comunidad del servidor.
config-document = Ajustes que difieren de los predeterminados.
config-version = Versión del esquema de configuración; se omite para la versión actual.
config-preset = Valores predeterminados según el tamaño del servidor; cada ajuste se puede cambiar igualmente.
config-log-channel = Canal donde el bot publica los registros de moderación.
config-log-webhook = Webhook con nombre para los registros.
config-moderator-roles = Roles cuyos miembros pueden usar los comandos de moderación.
config-modules = Ajustes de cada módulo, por id de módulo.
config-replies = Quién ve las respuestas de los comandos del módulo: "private" solo quien usó el comando, "public" todos en el canal. Sin definir: lo que elija el módulo.
config-texts = Reemplaza los textos del módulo por id de mensaje; {"{"}name{"}"} se sustituye por el nombre del argumento. Un valor vacío o que no sea texto mantiene el predeterminado.
replay-direct-message = MD a { $user }
role-name-timeout = Silenciado
role-name-voice = Silencio de voz
role-name-quarantine = Cuarentena
role-updated-reason = Closure actualizó el rol que dan las restricciones.
ticket-notification-gallery-approved = Se aprobó tu envío a la galería “{ $title }”.
ticket-notification-gallery-rejected = Se rechazó tu envío a la galería “{ $title }”.
ticket-notification-review-reason = Motivo de la revisión: { $reason }
ticket-notification-email-quota-exceeded = Se solicitaron demasiados correos de verificación recientemente. Inténtalo de nuevo más tarde.
ticket-notification-email-verification-subject = Verifica tu dirección de correo electrónico
ticket-notification-email-verification-body = Tu código de verificación es { $code}. Caduca en 15 minutos.
