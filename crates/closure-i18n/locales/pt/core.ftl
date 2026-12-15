# Messages shared by every module. Module specific text lives in each module's own catalog.
error-invalid = Essa solicitação não é válida: { $detail }
error-capability-denied = Este recurso não é permitido para esse módulo.
error-forbidden = Não tenho permissão para fazer isso.
error-hierarchy = Não posso fazer isso por causa da hierarquia de cargos. Meu cargo mais alto precisa estar acima do cargo mais alto do alvo.
error-not-found = Não consegui encontrar isso. Talvez tenha sido excluído.
error-dm-closed = Esse usuário não aceita mensagens diretas minhas.
error-dm-components-not-routable = A MD pode ter sido enviada, mas as rotas dos botões dela não puderam ser salvas. Não tente de novo, ou uma MD duplicada pode ser enviada.
error-dm-component-invalid = Este botão de mensagem direta é inválido ou expirou.
error-not-in-voice = Esse membro não está em um canal de voz.
error-rate-limited = O Discord está limitando minhas solicitações. Tente novamente em instantes.
error-transient = O Discord está com problemas no momento. Tente novamente em instantes.
error-fatal = Algo deu errado na comunicação com o Discord.
error-internal = Algo deu errado do meu lado. O incidente foi registrado.
error-module-disabled = Esse recurso está desativado neste servidor. Um administrador do servidor pode ativá-lo nas configurações.
error-command-failed = Algo deu errado ao executar esse comando. Tente novamente mais tarde.
error-not-set-up = Este comando não está configurado corretamente neste servidor. Peça a um administrador para verificar as configurações do módulo.
error-busy = O bot está ocupado com uma solicitação anterior. Tente novamente em um momento.

# Replies of the module SDK (closure-sdk).
sdk-done = Pronto.
sdk-not-yours = Isso não é para você.
sdk-gone = Isso não está mais disponível.
sdk-permission-level = Você não tem permissão para fazer isso aqui. É preciso o nível { $required }, e você está no nível { $actual }.
sdk-permission-denied = Você não tem permissão para fazer isso aqui.
sdk-cooldown = Tente novamente { $retry }.
sdk-bad-argument = O valor de `{ $option }` está faltando ou não é válido.
sdk-unit-day = { $n ->
    [one] { $n } dia
   *[other] { $n } dias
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
sdk-duration-none = menos de um segundo
sdk-target-self = Você não pode fazer isso com você mesmo.
sdk-target-bot = Você não pode fazer isso com um bot.
sdk-target-owner = Você não pode fazer isso com o dono do servidor.
sdk-target-higher = Você não pode fazer isso com alguém cujo cargo mais alto não está abaixo do seu.

# The moderation log, posted to the log channel of a server (closure-sdk `modlog`).
modlog-title = Caso #{ $number } · { $kind }
modlog-kind-warn = Aviso
modlog-kind-timeout = Castigo
modlog-kind-untimeout = Castigo removido
modlog-kind-vcmute = Silenciado na voz
modlog-kind-vcunmute = Voz reativada
modlog-kind-kick = Expulsão
modlog-kind-ban = Banimento
modlog-kind-unban = Desbanimento
modlog-kind-note = Nota
modlog-target = Alvo
modlog-moderator = Moderador
modlog-reason = Motivo
modlog-no-reason = Nenhum motivo informado
modlog-expires = Expira
modlog-revoked = Revogado
modlog-revoked-by = Por { $who } { $when }

# Punishments the SDK gives (closure-sdk `punish`): the direct messages, the notes and the errors.
punish-dm-warned = Você recebeu um aviso em um servidor. Motivo: { $reason } (Avisos ativos: { $active })
punish-dm-kicked = Você foi expulso de um servidor. Motivo: { $reason }
punish-dm-timed-out = Você recebeu um castigo em um servidor até { $until }. Motivo: { $reason }
punish-dm-banned = Você foi banido de um servidor. Motivo: { $reason }
punish-dm-banned-for = Você foi banido de um servidor até { $until }. Motivo: { $reason }
punish-dm-voice-muted = Você foi silenciado nos canais de voz de um servidor. Motivo: { $reason }
punish-dm-voice-muted-for = Você foi silenciado nos canais de voz de um servidor até { $until }. Motivo: { $reason }
punish-dm-not-delivered = (Não foi possível entregar a mensagem direta.)
punish-reason-none = nenhum motivo informado
punish-timeout-no-timer = O castigo não termina sozinho: não foi possível definir o temporizador dele.
punish-ban-no-timer = O banimento não termina sozinho: não foi possível definir o temporizador dele.
punish-vc-no-timer = O silenciamento de voz não termina sozinho: não foi possível definir o temporizador dele.
punish-timeout-too-long = O Discord permite um castigo de no máximo 28 dias.
punish-timeout-role-missing = Castigos por cargo precisam de um cargo: defina timeout_role nas configurações de moderação.
punish-role-forbidden = O bot não pode dar o cargo desta punição. Verifique se ele tem Gerenciar cargos e se o cargo mais alto dele está acima do cargo dedicado.
punish-role-unavailable = Não foi possível preparar o cargo desta punição. Verifique se o bot tem Gerenciar cargos e Gerenciar canais e tente novamente.
punish-roles-not-stripped = { $count } dos cargos do membro não puderam ser removidos, então o membro continua com eles.
role-created-reason = O Closure criou o cargo que as restrições dão.
restriction-audit = O Closure devolveu ou removeu os cargos de uma restrição de { $role } ({ $what }).
restriction-sync-reason = O Closure definiu as permissões de canal do cargo { $role }.
restriction-sync-done = A configuração dos canais de um cargo de restrição foi concluída: { $skipped } canais não puderam ser configurados, { $allowed } canais permitem que outro cargo ou um membro fale e { $unchecked } canais não foram verificados.
punish-voice-role-missing = Silenciamentos de voz por cargo precisam de um cargo: defina voice_mute_role nas configurações de moderação.
punish-ban-delete-days-range = Os dias de mensagens a excluir vão de 0 a 7.
sdk-expired = Isso expirou. Use o comando novamente.
reason-removed-by-case = removido pelo caso #{ $case }
reason-unbanned-by-case = desbanido pelo caso #{ $case }
reason-ban-ran-out = o banimento terminou
reason-ban-of-case-ran-out = o banimento do caso #{ $case } terminou
reason-timeout-of-case-ran-out = o castigo do caso #{ $case } terminou
span-not-understood = Horário desconhecido (ex.: 1h, amanhã 18:00).
span-past = Esse horário já passou ({ $zone }).
span-too-far = Mais de dez anos no futuro ({ $zone }).
text-command-usage = Uso: { $usage }
text-command-forms = Formulários não estão disponíveis para comandos de texto. Use o comando de barra.
config-timezone = O fuso de uma data digitada sem fuso: UTC, Z, um deslocamento como UTC+9, UTC+09:00, UTC-5, +09:00 ou -0500, ou um fuso fixo como Asia/Tokyo. Fusos com horário de verão são recusados; use um deslocamento fixo.
config-prefix = O prefixo dos comandos de texto, de 1 a 10 caracteres sem espaços. Se não estiver definido, os comandos de texto ficam desativados.
config-delete-after = Segundos até a mensagem ser excluída, de 1 a 86400. Se não estiver definido, ela é mantida.
config-emoji = Um emoji Unicode ou um personalizado como <:name:id> ou <a:name:id>. Uma string vazia significa sem emoji.
config-language = Idioma das mensagens do bot; `auto` segue o idioma da comunidade do servidor.
config-document = Configurações que diferem do padrão.
config-version = Versão do esquema de configuração; omitida para a versão atual.
config-preset = Padrões de acordo com o tamanho do servidor; cada configuração ainda pode ser alterada.
config-log-channel = Canal onde o bot publica os registros de moderação.
config-log-webhook = Webhook nomeado para os registros.
config-moderator-roles = Cargos cujos membros podem usar comandos de moderação.
config-modules = Configurações por módulo, indexadas pelo id do módulo.
config-replies = Quem vê as respostas dos comandos do módulo: "private" só quem usou o comando, "public" todos no canal. Se não estiver definido: como o módulo escolheu.
config-texts = Substitui os textos do módulo pelo id da mensagem; {"{"}name{"}"} é preenchido com o nome do argumento. Um valor vazio ou que não seja texto mantém o padrão.
replay-direct-message = MD para { $user }
role-name-timeout = Silenciado
role-name-voice = Silenciado na voz
role-name-quarantine = Quarentena
role-updated-reason = O Closure atualizou o cargo que as restrições dão.
ticket-notification-gallery-approved = Seu envio para a galeria “{ $title }” foi aprovado.
ticket-notification-gallery-rejected = Seu envio para a galeria “{ $title }” foi rejeitado.
ticket-notification-review-reason = Motivo da avaliação: { $reason }
ticket-notification-email-quota-exceeded = Muitos e-mails de verificação foram solicitados recentemente. Tente novamente mais tarde.
ticket-notification-email-verification-subject = Verifique seu endereço de e-mail
ticket-notification-email-verification-body = Seu código de verificação é { $code}. Ele expira em 15 minutos.
