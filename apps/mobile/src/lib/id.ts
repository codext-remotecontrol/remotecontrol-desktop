export const ID_LENGTH = 9

export type IdProblem = 'incomplete' | 'leading-zero'

export function idDigits(input: string): string {
  return input.replace(/\D+/g, '')
}

export function idProblem(digits: string): IdProblem | null {
  if (digits.startsWith('0')) return 'leading-zero'
  return digits.length === ID_LENGTH ? null : 'incomplete'
}

/** 123456789 -> 123 456 789, also while typing. */
export function formatId(input: string): string {
  return idDigits(input)
    .slice(0, ID_LENGTH)
    .replace(/(\d{3})(?=\d)/g, '$1 ')
}

/** The first ID in a text such as "My ID is 123 456 789." */
export function findId(text: string): string | null {
  const match = text.match(/(?:^|\D)([1-9](?:[\s-]?\d){8})(?!\d)/)
  return match?.[1] ? idDigits(match[1]) : null
}
