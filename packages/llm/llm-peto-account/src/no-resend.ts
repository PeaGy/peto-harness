/**
 * Peto: carry the gateway's refusal of automatic resends into the failure. Peto Web answers a failure that a resend
 * cannot fix, or that already cost the account a model call, with the OpenAI SDK header `x-should-retry: false`. pi-ai
 * keeps only the response body in its failure text, so the refusal travels there as one more field of the error object.
 * @module @deepseek-ai/dsh-llm-peto-account/no-resend
 */

/** Field added to the gateway's error object; {@link refusedMessage} reads it back. */
const REFUSED_FIELD = 'should_retry'

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null
}

/**
 * Wrap a fetch so that an error answer marked `x-should-retry: false` names that refusal in its body.
 * @param base - fetch that sends the request.
 * @returns a fetch for the model requests of one Peto Web origin; every other answer passes through unchanged.
 */
export function markRefusedResends(base: typeof globalThis.fetch): typeof globalThis.fetch {
  return async (input, init) => {
    const response = await base(input, init)
    if (response.ok || response.headers.get('x-should-retry') !== 'false') return response
    const text = await response.text()
    const headers = new Headers(response.headers)
    // The body was decoded and may change length, so its transfer headers no longer describe it.
    headers.delete('content-encoding')
    headers.delete('content-length')
    return new Response(withRefusal(text), { status: response.status, statusText: response.statusText, headers })
  }
}

/** @returns the error body with the refusal added, or the text as received when it is not the gateway's shape. */
function withRefusal(text: string): string {
  try {
    const body: unknown = JSON.parse(text)
    if (isRecord(body) && isRecord(body.error)) return JSON.stringify({ ...body, error: { ...body.error, [REFUSED_FIELD]: false } })
  } catch {
    // Not JSON, so not written by the gateway.
  }
  return text
}

/**
 * Read the gateway's error object out of a failure message. pi-ai renders it as JSON after its prefix,
 * `peto API error (429): {"message": …, "code": "usage_week", "resets_at": …}`.
 * @param failure - the provider failure text.
 * @returns the error object, or undefined for a failure of any other origin.
 */
export function gatewayError(failure: string): Readonly<Record<string, unknown>> | undefined {
  const start = failure.indexOf('{')
  if (start < 0) return undefined
  let body: unknown
  try {
    body = JSON.parse(failure.slice(start))
  } catch {
    return undefined
  }
  if (!isRecord(body)) return undefined
  return isRecord(body.error) ? body.error : body
}

/**
 * @param failure - the provider failure text.
 * @returns the gateway's own message when it refused automatic resends of this request.
 */
export function refusedMessage(failure: string): string | undefined {
  const error = gatewayError(failure)
  return error?.[REFUSED_FIELD] === false && typeof error.message === 'string' && error.message !== '' ? error.message : undefined
}
