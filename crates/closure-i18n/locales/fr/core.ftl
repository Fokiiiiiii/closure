# Messages shared by every module. Module specific text lives in each module's own catalog.
error-invalid = Cette requête n'est pas valide : { $detail }
error-capability-denied = Cette fonctionnalité n'est pas autorisée pour ce module.
error-forbidden = Je n'ai pas la permission de faire ça.
error-hierarchy = Je ne peux pas faire ça à cause de la hiérarchie des rôles. Mon rôle le plus haut doit être au-dessus du rôle le plus haut de la cible.
error-not-found = Je n'ai pas trouvé cet élément. Il a peut-être été supprimé.
error-dm-closed = Cet utilisateur n'accepte pas mes messages privés.
error-dm-components-not-routable = Le MP a peut-être été envoyé, mais les routes de ses boutons n'ont pas pu être enregistrées. Ne réessaie pas, sinon tu risques d'envoyer un MP en double.
error-dm-component-invalid = Ce bouton de message privé n'est pas valide ou a expiré.
error-not-in-voice = Ce membre n'est pas dans un salon vocal.
error-rate-limited = Discord limite mon débit. Réessaie dans un instant.
error-transient = Discord rencontre des problèmes en ce moment. Réessaie dans un instant.
error-fatal = Une erreur s'est produite lors de la communication avec Discord.
error-internal = Une erreur s'est produite de mon côté. L'incident a été enregistré.
error-module-disabled = Cette fonctionnalité est désactivée sur ce serveur. Un administrateur du serveur peut l'activer dans les paramètres.
error-command-failed = Une erreur s'est produite lors de l'exécution de cette commande. Réessaie plus tard.
error-not-set-up = Cette commande n'est pas correctement configurée sur ce serveur. Demande à un administrateur de vérifier les paramètres du module.
error-busy = Le bot traite une demande précédente. Réessaie dans un instant.

# Replies of the module SDK (closure-sdk).
sdk-done = Terminé.
sdk-not-yours = Ce n'est pas pour toi.
sdk-gone = Ce n'est plus disponible.
sdk-permission-level = Tu n'as pas le droit de faire ça ici. Il faut le niveau { $required } et tu es au niveau { $actual }.
sdk-permission-denied = Tu n'as pas le droit de faire ça ici.
sdk-cooldown = Réessaie { $retry }.
sdk-bad-argument = La valeur de `{ $option }` est manquante ou n'est pas valide.
sdk-unit-day = { $n ->
    [one] { $n } jour
   *[other] { $n } jours
}
sdk-unit-hour = { $n ->
    [one] { $n } heure
   *[other] { $n } heures
}
sdk-unit-minute = { $n ->
    [one] { $n } minute
   *[other] { $n } minutes
}
sdk-unit-second = { $n ->
    [one] { $n } seconde
   *[other] { $n } secondes
}
sdk-duration-none = moins d'une seconde
sdk-target-self = Tu ne peux pas faire ça à toi-même.
sdk-target-bot = Tu ne peux pas faire ça à un bot.
sdk-target-owner = Tu ne peux pas faire ça au propriétaire du serveur.
sdk-target-higher = Tu ne peux pas faire ça à quelqu'un dont le rôle le plus haut n'est pas sous le tien.

# The moderation log, posted to the log channel of a server (closure-sdk `modlog`).
modlog-title = Cas #{ $number } · { $kind }
modlog-kind-warn = Avertissement
modlog-kind-timeout = Exclusion temporaire
modlog-kind-untimeout = Exclusion temporaire levée
modlog-kind-vcmute = Mise en sourdine vocale
modlog-kind-vcunmute = Fin de sourdine vocale
modlog-kind-kick = Expulsion
modlog-kind-ban = Bannissement
modlog-kind-unban = Débannissement
modlog-kind-note = Note
modlog-target = Cible
modlog-moderator = Modérateur
modlog-reason = Raison
modlog-no-reason = Aucune raison donnée
modlog-expires = Expire
modlog-revoked = Révoqué
modlog-revoked-by = Par { $who } { $when }

# Punishments the SDK gives (closure-sdk `punish`): the direct messages, the notes and the errors.
punish-dm-warned = Tu as reçu un avertissement sur un serveur. Raison : { $reason } (Avertissements actifs : { $active })
punish-dm-kicked = Tu as été expulsé(e) d'un serveur. Raison : { $reason }
punish-dm-timed-out = Tu as été exclu(e) temporairement d'un serveur jusqu'au { $until }. Raison : { $reason }
punish-dm-banned = Tu as été banni(e) d'un serveur. Raison : { $reason }
punish-dm-banned-for = Tu as été banni(e) d'un serveur jusqu'au { $until }. Raison : { $reason }
punish-dm-voice-muted = Tu as été rendu(e) muet(te) dans les salons vocaux d'un serveur. Raison : { $reason }
punish-dm-voice-muted-for = Tu as été rendu(e) muet(te) dans les salons vocaux d'un serveur jusqu'au { $until }. Raison : { $reason }
punish-dm-not-delivered = (Le message privé n'a pas pu être remis.)
punish-reason-none = aucune raison donnée
punish-timeout-no-timer = L'exclusion temporaire ne prendra pas fin d'elle-même : son minuteur n'a pas pu être réglé.
punish-ban-no-timer = Le bannissement ne prendra pas fin de lui-même : son minuteur n'a pas pu être réglé.
punish-vc-no-timer = La sourdine vocale ne prendra pas fin d'elle-même : son minuteur n'a pas pu être réglé.
punish-timeout-too-long = Discord autorise une exclusion temporaire de 28 jours au maximum.
punish-timeout-role-missing = Les exclusions temporaires par rôle nécessitent un rôle : définis timeout_role dans les paramètres de modération.
punish-role-forbidden = Le bot ne peut pas attribuer le rôle de cette sanction. Vérifie qu'il a la permission Gérer les rôles et que son rôle le plus haut est au-dessus du rôle dédié.
punish-role-unavailable = Le rôle de cette sanction n'a pas pu être configuré. Vérifie que le bot a les permissions Gérer les rôles et Gérer les salons, puis réessaie.
punish-roles-not-stripped = { $count } des rôles du membre n'ont pas pu lui être retirés, il les garde donc.
role-created-reason = Closure a créé le rôle attribué par les restrictions.
restriction-audit = Closure a rendu ou retiré les rôles d'une restriction { $role } ({ $what }).
restriction-sync-reason = Closure a réglé les permissions des salons pour le rôle { $role }.
restriction-sync-done = La configuration des salons d'un rôle de restriction est terminée : { $skipped } salons n'ont pas pu être configurés, { $allowed } salons laissent un autre rôle ou un membre parler, et { $unchecked } salons n'ont pas été vérifiés.
punish-voice-role-missing = Les sourdines vocales par rôle nécessitent un rôle : définis voice_mute_role dans les paramètres de modération.
punish-ban-delete-days-range = Le nombre de jours de messages à supprimer va de 0 à 7.
sdk-expired = Ceci a expiré, utilise à nouveau la commande.
reason-removed-by-case = levé par le cas #{ $case }
reason-unbanned-by-case = débanni par le cas #{ $case }
reason-ban-ran-out = le bannissement a expiré
reason-ban-of-case-ran-out = le bannissement du cas #{ $case } a expiré
reason-timeout-of-case-ran-out = l'exclusion temporaire du cas #{ $case } a expiré
span-not-understood = Moment inconnu (p. ex. 1h, tomorrow 18:00).
span-past = Ce moment est déjà passé ({ $zone }).
span-too-far = Plus de dix ans dans le futur ({ $zone }).
text-command-usage = Utilisation : { $usage }
text-command-forms = Les formulaires ne sont pas disponibles pour les commandes textuelles. Utilise plutôt la commande slash.
config-timezone = Le fuseau d'une date saisie sans fuseau : UTC, Z, un décalage comme UTC+9, UTC+09:00, UTC-5, +09:00 ou -0500, ou un fuseau fixe comme Asia/Tokyo. Les fuseaux avec heure d'été sont refusés ; utilise plutôt un décalage fixe.
config-prefix = Le préfixe des commandes textuelles, de 1 à 10 caractères sans espace. Non défini, les commandes textuelles sont désactivées.
config-delete-after = Secondes après lesquelles le message est supprimé, de 1 à 86400. Non défini, il est conservé.
config-emoji = Un emoji Unicode, ou un emoji personnalisé sous la forme <:name:id> ou <a:name:id>. Une chaîne vide signifie aucun emoji.
config-language = Langue des messages du bot ; `auto` suit la langue de la communauté du serveur.
config-document = Paramètres qui diffèrent des valeurs par défaut.
config-version = Version du schéma de configuration ; omise pour la version actuelle.
config-preset = Valeurs par défaut adaptées à la taille du serveur ; chaque paramètre peut toujours être modifié.
config-log-channel = Salon où le bot publie les logs de modération.
config-log-webhook = Webhook nommé pour les logs.
config-moderator-roles = Rôles dont les membres peuvent utiliser les commandes de modération.
config-modules = Paramètres par module, indexés par l'ID du module.
config-replies = Qui voit les réponses des commandes du module : "private" uniquement l'utilisateur qui a utilisé la commande, "public" tout le monde dans le salon. Non défini : selon le choix du module.
config-texts = Remplace les textes du module par ID de message ; {"{"}name{"}"} est remplacé par le nom de l'argument. Une valeur vide ou non textuelle garde le texte par défaut.
replay-direct-message = MP à { $user }
role-name-timeout = Muet
role-name-voice = Muet vocal
role-name-quarantine = Quarantaine
role-updated-reason = Closure a mis à jour le rôle attribué par les restrictions.
ticket-notification-gallery-approved = Ta proposition pour la galerie « { $title } » a été approuvée.
ticket-notification-gallery-rejected = Ta proposition pour la galerie « { $title } » a été refusée.
ticket-notification-review-reason = Motif de l'examen : { $reason }
ticket-notification-email-quota-exceeded = Trop d'e-mails de vérification ont été demandés récemment. Réessaie plus tard.
ticket-notification-email-verification-subject = Vérifie ton adresse e-mail
ticket-notification-email-verification-body = Ton code de vérification est { $code}. Il expire dans 15 minutes.
