# Messages shared by every module. Module specific text lives in each module's own catalog.
error-invalid = Diese Anfrage ist ungültig: { $detail }
error-capability-denied = Diese Funktion ist für dieses Modul nicht erlaubt.
error-forbidden = Ich habe keine Berechtigung dafür.
error-hierarchy = Das geht wegen der Rollenhierarchie nicht. Meine höchste Rolle muss über der höchsten Rolle des Ziels liegen.
error-not-found = Das konnte ich nicht finden. Es wurde möglicherweise gelöscht.
error-dm-closed = Dieser Benutzer nimmt keine Direktnachrichten von mir an.
error-dm-components-not-routable = Die DM wurde möglicherweise gesendet, aber ihre Buttons konnten nicht gespeichert werden. Versuche es nicht erneut, sonst wird die DM eventuell doppelt gesendet.
error-dm-component-invalid = Dieser Button in der Direktnachricht ist ungültig oder abgelaufen.
error-not-in-voice = Dieses Mitglied ist in keinem Sprachkanal.
error-rate-limited = Discord begrenzt gerade meine Anfragen. Bitte versuche es gleich noch einmal.
error-transient = Discord hat gerade Probleme. Bitte versuche es gleich noch einmal.
error-fatal = Bei der Kommunikation mit Discord ist etwas schiefgelaufen.
error-internal = Bei mir ist etwas schiefgelaufen. Der Vorfall wurde protokolliert.
error-module-disabled = Diese Funktion ist auf diesem Server deaktiviert. Ein Server-Admin kann sie in den Einstellungen aktivieren.
error-command-failed = Beim Ausführen dieses Befehls ist etwas schiefgelaufen. Bitte versuche es später erneut.
error-not-set-up = Dieser Befehl ist auf diesem Server nicht richtig eingerichtet. Bitte einen Admin, die Moduleinstellungen zu prüfen.
error-busy = Der Bot ist noch mit einer früheren Anfrage beschäftigt. Bitte versuche es gleich noch einmal.

# Replies of the module SDK (closure-sdk).
sdk-done = Erledigt.
sdk-not-yours = Das ist nicht für dich.
sdk-gone = Das ist nicht mehr verfügbar.
sdk-permission-level = Du darfst das hier nicht tun. Dafür ist Stufe { $required } nötig, du hast Stufe { $actual }.
sdk-permission-denied = Du darfst das hier nicht tun.
sdk-cooldown = Bitte versuche es { $retry } erneut.
sdk-bad-argument = Der Wert von `{ $option }` fehlt oder ist ungültig.
sdk-unit-day = { $n ->
    [one] { $n } Tag
   *[other] { $n } Tage
}
sdk-unit-hour = { $n ->
    [one] { $n } Stunde
   *[other] { $n } Stunden
}
sdk-unit-minute = { $n ->
    [one] { $n } Minute
   *[other] { $n } Minuten
}
sdk-unit-second = { $n ->
    [one] { $n } Sekunde
   *[other] { $n } Sekunden
}
sdk-duration-none = weniger als eine Sekunde
sdk-target-self = Das kannst du nicht bei dir selbst tun.
sdk-target-bot = Das kannst du nicht bei einem Bot tun.
sdk-target-owner = Das kannst du nicht beim Eigentümer des Servers tun.
sdk-target-higher = Das kannst du nicht bei jemandem tun, dessen höchste Rolle nicht unter deiner liegt.

# The moderation log, posted to the log channel of a server (closure-sdk `modlog`).
modlog-title = Fall #{ $number } · { $kind }
modlog-kind-warn = Verwarnung
modlog-kind-timeout = Timeout
modlog-kind-untimeout = Timeout aufgehoben
modlog-kind-vcmute = Sprachstummschaltung
modlog-kind-vcunmute = Sprachstummschaltung aufgehoben
modlog-kind-kick = Kick
modlog-kind-ban = Bann
modlog-kind-unban = Entbannung
modlog-kind-note = Notiz
modlog-target = Ziel
modlog-moderator = Moderator
modlog-reason = Grund
modlog-no-reason = Kein Grund angegeben
modlog-expires = Läuft ab
modlog-revoked = Widerrufen
modlog-revoked-by = Von { $who } { $when }

# Punishments the SDK gives (closure-sdk `punish`): the direct messages, the notes and the errors.
punish-dm-warned = Du wurdest auf einem Server verwarnt. Grund: { $reason } (Aktive Verwarnungen: { $active })
punish-dm-kicked = Du wurdest von einem Server gekickt. Grund: { $reason }
punish-dm-timed-out = Du hast auf einem Server einen Timeout bis { $until } erhalten. Grund: { $reason }
punish-dm-banned = Du wurdest von einem Server gebannt. Grund: { $reason }
punish-dm-banned-for = Du wurdest von einem Server bis { $until } gebannt. Grund: { $reason }
punish-dm-voice-muted = Du wurdest auf einem Server in Sprachkanälen stummgeschaltet. Grund: { $reason }
punish-dm-voice-muted-for = Du wurdest auf einem Server bis { $until } in Sprachkanälen stummgeschaltet. Grund: { $reason }
punish-dm-not-delivered = (Die Direktnachricht konnte nicht zugestellt werden.)
punish-reason-none = kein Grund angegeben
punish-timeout-no-timer = Der Timeout endet nicht von selbst: Sein Timer konnte nicht gesetzt werden.
punish-ban-no-timer = Der Bann endet nicht von selbst: Sein Timer konnte nicht gesetzt werden.
punish-vc-no-timer = Die Sprachstummschaltung endet nicht von selbst: Ihr Timer konnte nicht gesetzt werden.
punish-timeout-too-long = Discord erlaubt einen Timeout von höchstens 28 Tagen.
punish-timeout-role-missing = Timeouts per Rolle brauchen eine Rolle: Lege timeout_role in den Moderationseinstellungen fest.
punish-role-forbidden = Der Bot darf die Rolle für diese Strafe nicht vergeben. Prüfe, ob er „Rollen verwalten“ hat und seine höchste Rolle über der vorgesehenen Rolle liegt.
punish-role-unavailable = Die Rolle für diese Strafe konnte nicht eingerichtet werden. Prüfe, ob der Bot „Rollen verwalten“ und „Kanäle verwalten“ hat, und versuche es erneut.
punish-roles-not-stripped = { $count } Rollen des Mitglieds konnten nicht entfernt werden, daher behält das Mitglied sie.
role-created-reason = Closure hat die Rolle erstellt, die Einschränkungen vergeben.
restriction-audit = Closure hat die Rollen einer { $role }-Einschränkung zurückgegeben oder entfernt ({ $what }).
restriction-sync-reason = Closure hat die Kanalberechtigungen der Rolle { $role } festgelegt.
restriction-sync-done = Die Kanaleinrichtung einer Einschränkungsrolle ist fertig: { $skipped } Kanäle konnten nicht eingerichtet werden, in { $allowed } Kanälen darf eine andere Rolle oder ein Mitglied sprechen, und { $unchecked } Kanäle wurden nicht geprüft.
punish-voice-role-missing = Sprachstummschaltungen per Rolle brauchen eine Rolle: Lege voice_mute_role in den Moderationseinstellungen fest.
punish-ban-delete-days-range = Die Tage zu löschender Nachrichten liegen zwischen 0 und 7.
sdk-expired = Das ist abgelaufen, verwende den Befehl erneut.
reason-removed-by-case = durch Fall #{ $case } aufgehoben
reason-unbanned-by-case = durch Fall #{ $case } entbannt
reason-ban-ran-out = der Bann ist abgelaufen
reason-ban-of-case-ran-out = der Bann von Fall #{ $case } ist abgelaufen
reason-timeout-of-case-ran-out = der Timeout von Fall #{ $case } ist abgelaufen
span-not-understood = Unbekannte Zeitangabe (z. B. 1h, tomorrow 18:00).
span-past = Dieser Zeitpunkt liegt in der Vergangenheit ({ $zone }).
span-too-far = Mehr als zehn Jahre entfernt ({ $zone }).
text-command-usage = Verwendung: { $usage }
text-command-forms = Formulare sind für Textbefehle nicht verfügbar. Verwende stattdessen den Slash-Befehl.
config-timezone = Die Zeitzone für ein Datum ohne Zeitzone: UTC, Z, ein Versatz wie UTC+9, UTC+09:00, UTC-5, +09:00 oder -0500 oder eine feste Zone wie Asia/Tokyo. Zonen mit Sommerzeit werden abgelehnt; verwende stattdessen einen festen Versatz.
config-prefix = Das Präfix für Textbefehle, 1 bis 10 Zeichen ohne Leerzeichen. Nicht gesetzt sind Textbefehle aus.
config-delete-after = Sekunden, nach denen die Nachricht gelöscht wird, 1 bis 86400. Nicht gesetzt bleibt sie erhalten.
config-emoji = Ein Unicode-Emoji oder ein eigenes als <:name:id> oder <a:name:id>. Ein leerer String bedeutet kein Emoji.
config-language = Sprache der Bot-Nachrichten; `auto` folgt der Community-Sprache des Servers.
config-document = Einstellungen, die von den Standardwerten abweichen.
config-version = Version des Konfigurationsschemas; bei der aktuellen Version weggelassen.
config-preset = Standardwerte passend zur Servergröße; jede Einstellung kann weiterhin überschrieben werden.
config-log-channel = Kanal, in dem der Bot Moderationslogs postet.
config-log-webhook = Benannter Webhook für Logs.
config-moderator-roles = Rollen, deren Mitglieder Moderationsbefehle verwenden dürfen.
config-modules = Einstellungen pro Modul, nach Modul-ID.
config-replies = Wer die Antworten auf die Befehle des Moduls sieht: "private" nur der Benutzer, der den Befehl verwendet hat, "public" alle im Kanal. Nicht gesetzt: wie vom Modul gewählt.
config-texts = Ersetzt die Texte des Moduls nach Nachrichten-ID; {"{"}name{"}"} wird mit dem Argumentnamen gefüllt. Ein leerer oder nicht textueller Wert behält den Standard.
replay-direct-message = DM an { $user }
role-name-timeout = Stumm
role-name-voice = VC-Stumm
role-name-quarantine = Quarantäne
role-updated-reason = Closure hat die Rolle aktualisiert, die Einschränkungen vergeben.
ticket-notification-gallery-approved = Deine Galerie-Einreichung „{ $title }“ wurde angenommen.
ticket-notification-gallery-rejected = Deine Galerie-Einreichung „{ $title }“ wurde abgelehnt.
ticket-notification-review-reason = Grund der Prüfung: { $reason }
ticket-notification-email-quota-exceeded = In letzter Zeit wurden zu viele Bestätigungs-E-Mails angefordert. Versuche es später erneut.
ticket-notification-email-verification-subject = Bestätige deine E-Mail-Adresse
ticket-notification-email-verification-body = Dein Bestätigungscode lautet { $code}. Er läuft in 15 Minuten ab.
