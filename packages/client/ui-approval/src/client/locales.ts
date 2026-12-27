/** `approval` namespace dictionaries. */

/** Simplified Chinese dictionary and key-set source of truth. */
export const zh = {
  waiting: '等待审批',
  'detail.aria': '审批详情',
  escalation: '工具 {toolName} 请求越权执行',
  reject: '拒绝',
  rejectCountdown: '拒绝 ({seconds}s)',
  allow: '允许',
  allowOnce: '允许一次',
  rememberChoice: '记住我的选择',
  rememberChoiceForApp: '记住对此应用的选择',
  rememberCommand: '在本会话剩余时间内允许 {command}，参数不限',
  rememberExactCommand: '在本会话剩余时间内允许这条完全相同的命令',
  rememberDirectory: '在本会话剩余时间内允许修改 {directory} 中的文件',
} satisfies Record<string, string>

/** Approval dictionary key union. */
export type ApprovalKey = keyof typeof zh

/** English dictionary, checked against the Chinese key set. */
export const en = {
  waiting: 'Waiting for approval',
  'detail.aria': 'Approval details',
  escalation: 'Tool {toolName} requests privileged execution',
  reject: 'Reject',
  rejectCountdown: 'Reject ({seconds}s)',
  allow: 'Allow',
  allowOnce: 'Allow once',
  rememberChoice: 'Remember my choice',
  rememberChoiceForApp: 'Remember my choice for this app',
  rememberCommand: 'Allow {command} with any arguments for the rest of this session',
  rememberExactCommand: 'Allow this exact command for the rest of this session',
  rememberDirectory: 'Allow file changes in {directory} for the rest of this session',
} satisfies Record<ApprovalKey, string>

/** Japanese copy, checked against the English keys. */
export const ja = {
  'waiting': '承認待ち',
  'detail.aria': '承認の詳細',
  'escalation': 'ツール {toolName} が特権実行を要求しています',
  'reject': '拒否',
  'rejectCountdown': '拒否 ({seconds}s)',
  'allow': '許可',
  'allowOnce': '1 回だけ許可',
  'rememberChoice': '選択を記憶する',
  'rememberChoiceForApp': 'このアプリの選択を記憶する',
  'rememberCommand': 'このセッションの間、引数を問わず {command} を許可する',
  'rememberExactCommand': 'このセッションの間、まったく同じコマンドを許可する',
  'rememberDirectory': 'このセッションの間、{directory} 内のファイル変更を許可する',
} satisfies Record<keyof typeof en, string>

/** Spanish dictionary, checked against the English keys. */
export const es = {
  waiting: 'Esperando aprobación',
  'detail.aria': 'Detalles de aprobación',
  escalation: 'La herramienta {toolName} solicita ejecución privilegiada',
  reject: 'Rechazar',
  rejectCountdown: 'Rechazar ({seconds}s)',
  allow: 'Permitir',
  allowOnce: 'permitir una vez',
  rememberChoice: 'Recordar mi elección',
  rememberChoiceForApp: 'Recordar mi elección para esta aplicación',
  rememberCommand: 'Permitir {command} con cualquier argumento durante el resto de esta sesión',
  rememberExactCommand: 'Permitir este mismo comando exacto durante el resto de esta sesión',
  rememberDirectory: 'Permitir cambios de archivos en {directory} durante el resto de esta sesión',
} satisfies Record<keyof typeof en, string>

/** French dictionary, checked against the English keys. */
export const fr = {
  waiting: "En attente d'approbation",
  'detail.aria': "Détails de l'approbation",
  escalation: "L'outil {toolName} demande une exécution privilégiée",
  reject: 'Rejeter',
  rejectCountdown: 'Rejeter ({seconds}s)',
  allow: 'Autoriser',
  allowOnce: 'Autoriser une fois',
  rememberChoice: 'Mémoriser mon choix',
  rememberChoiceForApp: 'Mémoriser mon choix pour cette application',
  rememberCommand: 'Autoriser {command} avec tous les arguments jusqu’à la fin de cette session',
  rememberExactCommand: 'Autoriser exactement cette commande jusqu’à la fin de cette session',
  rememberDirectory: 'Autoriser les modifications de fichiers dans {directory} jusqu’à la fin de cette session',
} satisfies Record<keyof typeof en, string>

/** German dictionary, checked against the English keys. */
export const de = {
  waiting: 'Warten auf Genehmigung',
  'detail.aria': 'Einzelheiten zur Genehmigung',
  escalation: 'Tool {toolName} fordert privilegierte Ausführung an',
  reject: 'Ablehnen',
  rejectCountdown: 'Ablehnen ({seconds}s)',
  allow: 'Erlauben',
  allowOnce: 'Einmal zulassen',
  rememberChoice: 'Meine Auswahl merken',
  rememberChoiceForApp: 'Meine Auswahl für diese App merken',
  rememberCommand: '{command} mit beliebigen Argumenten für den Rest dieser Sitzung erlauben',
  rememberExactCommand: 'Genau diesen Befehl für den Rest dieser Sitzung erlauben',
  rememberDirectory: 'Dateiänderungen in {directory} für den Rest dieser Sitzung erlauben',
} satisfies Record<keyof typeof en, string>

/** Russian dictionary, checked against the English keys. */
export const ru = {
  waiting: 'Ожидание одобрения',
  'detail.aria': 'Подробности одобрения',
  escalation: 'Инструмент {toolName} запрашивает привилегированное выполнение',
  reject: 'Отклонить',
  rejectCountdown: 'Отклонить ({seconds} с)',
  allow: 'Разрешить',
  allowOnce: 'Разрешить один раз',
  rememberChoice: 'Запомнить мой выбор',
  rememberChoiceForApp: 'Запомнить мой выбор для этого приложения',
  rememberCommand: 'Разрешить {command} с любыми аргументами до конца этого сеанса',
  rememberExactCommand: 'Разрешить в точности эту команду до конца этого сеанса',
  rememberDirectory: 'Разрешить изменения файлов в {directory} до конца этого сеанса',
} satisfies Record<keyof typeof en, string>

/** Portuguese dictionary, checked against the English keys. */
export const pt = {
  waiting: 'Aguardando aprovação',
  'detail.aria': 'Detalhes de aprovação',
  escalation: 'A ferramenta {toolName} solicita execução privilegiada',
  reject: 'Rejeitar',
  rejectCountdown: 'Rejeitar ({seconds}s)',
  allow: 'Permitir',
  allowOnce: 'Permitir uma vez',
  rememberChoice: 'Lembrar minha escolha',
  rememberChoiceForApp: 'Lembrar minha escolha para este aplicativo',
  rememberCommand: 'Permitir {command} com quaisquer argumentos pelo resto desta sessão',
  rememberExactCommand: 'Permitir exatamente este comando pelo resto desta sessão',
  rememberDirectory: 'Permitir alterações de arquivos em {directory} pelo resto desta sessão',
} satisfies Record<keyof typeof en, string>
