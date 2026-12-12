/** Approval prompt in every shipped interface language; `name` is the matched file or directory name. */
const messages = {
  en: (name: string): string => `Allow access to ${name}? It may contain passwords or API keys, and anything read from it is sent to the AI model.`,
  zh: (name: string): string => `允许访问 ${name} 吗？其中可能包含密码或 API 密钥，读取的内容会发送给 AI 模型。`,
  ja: (name: string): string => `${name} へのアクセスを許可しますか？パスワードや API キーが含まれている可能性があり、読み取った内容は AI モデルに送信されます。`,
  es: (name: string): string => `¿Permitir el acceso a ${name}? Puede contener contraseñas o claves de API, y lo que se lea se envía al modelo de IA.`,
  fr: (name: string): string => `Autoriser l'accès à ${name} ? Ce fichier peut contenir des mots de passe ou des clés API, et ce qui est lu est envoyé au modèle d'IA.`,
  de: (name: string): string => `Zugriff auf ${name} erlauben? Die Datei kann Passwörter oder API-Schlüssel enthalten, und Gelesenes wird an das KI-Modell gesendet.`,
  ru: (name: string): string => `Разрешить доступ к ${name}? Там могут быть пароли или ключи API, а прочитанное отправляется модели ИИ.`,
  pt: (name: string): string => `Permitir o acesso a ${name}? Pode conter senhas ou chaves de API, e o que for lido é enviado ao modelo de IA.`,
}

/**
 * Build the localized approval prompt.
 * @param name - matched file or directory name.
 * @returns one complete prompt per interface language.
 */
export function secretFilePrompt(name: string): { readonly en: string; readonly [locale: string]: string } {
  return {
    en: messages.en(name), zh: messages.zh(name), ja: messages.ja(name), es: messages.es(name),
    fr: messages.fr(name), de: messages.de(name), ru: messages.ru(name), pt: messages.pt(name),
  }
}
