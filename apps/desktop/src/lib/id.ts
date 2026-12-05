export const ID_LENGTH = 9

export type IdProblem = 'empty' | 'incomplete' | 'leading-zero' | 'too-long'

export function idDigits(input: string): string {
  return input.replace(/\D+/g, '')
}

export function normalizeId(input: string): string | null {
  if (/[^\d\s-]/.test(input.trim())) return null
  const digits = idDigits(input)
  return validateIdDigits(digits) === null ? digits : null
}

export function validateIdDigits(digits: string): IdProblem | null {
  if (digits.length === 0) return 'empty'
  if (digits[0] === '0') return 'leading-zero'
  if (digits.length < ID_LENGTH) return 'incomplete'
  if (digits.length > ID_LENGTH) return 'too-long'
  return null
}

export function formatId(id: string): string {
  const digits = idDigits(id)
  return digits.replace(/(\d{3})(?=\d)/g, '$1 ')
}

export type IdInputResult = { value: string; digits: string; caret: number }

export function formatIdInput(raw: string, caret: number = raw.length): IdInputResult {
  const digitsBeforeCaret = idDigits(raw.slice(0, caret)).length
  const digits = idDigits(raw).slice(0, ID_LENGTH)
  const value = formatId(digits)
  const clamped = Math.min(digitsBeforeCaret, digits.length)
  let pos = 0
  let seen = 0
  while (pos < value.length && seen < clamped) {
    if (value[pos] !== ' ') seen++
    pos++
  }
  return { value, digits, caret: pos }
}

export function extractIdFromText(text: string): string | null {
  const match = text.match(/(?:^|\D)([1-9](?:[\s-]?\d){8})(?!\d)/)
  if (!match) return null
  return idDigits(match[1])
}
