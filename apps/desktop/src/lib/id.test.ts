import { describe, expect, it } from 'vitest'
import { extractIdFromText, formatId, formatIdInput, normalizeId, validateIdDigits } from './id'

describe('id', () => {
  it('formats in groups of three', () => {
    expect(formatId('123456789')).toBe('123 456 789')
    expect(formatId('1234')).toBe('123 4')
    expect(formatId('123')).toBe('123')
    expect(formatId('')).toBe('')
  })

  it('normalizes accepted spellings', () => {
    expect(normalizeId('123 456 789')).toBe('123456789')
    expect(normalizeId('123-456-789')).toBe('123456789')
    expect(normalizeId(' 123456789 ')).toBe('123456789')
    expect(normalizeId('023456789')).toBeNull()
    expect(normalizeId('12345678')).toBeNull()
    expect(normalizeId('1234567890')).toBeNull()
    expect(normalizeId('12345678a')).toBeNull()
  })

  it('reports validation problems', () => {
    expect(validateIdDigits('')).toBe('empty')
    expect(validateIdDigits('0')).toBe('leading-zero')
    expect(validateIdDigits('1234')).toBe('incomplete')
    expect(validateIdDigits('1234567890')).toBe('too-long')
    expect(validateIdDigits('123456789')).toBeNull()
  })

  it('formats live input and keeps the caret after the same digit', () => {
    expect(formatIdInput('1234')).toEqual({ value: '123 4', digits: '1234', caret: 5 })
    expect(formatIdInput('123 4567', 8)).toEqual({ value: '123 456 7', digits: '1234567', caret: 9 })
    expect(formatIdInput('123 456 7890')).toMatchObject({ value: '123 456 789', digits: '123456789' })
    expect(formatIdInput('12a3', 4)).toEqual({ value: '123', digits: '123', caret: 3 })
    expect(formatIdInput('123 456', 2)).toEqual({ value: '123 456', digits: '123456', caret: 2 })
    expect(formatIdInput('123 x456', 5).caret).toBe(3)
  })

  it('extracts an id from pasted text', () => {
    expect(extractIdFromText('My ID is 123 456 789, thanks')).toBe('123456789')
    expect(extractIdFromText('123-456-789')).toBe('123456789')
    expect(extractIdFromText('phone 0123456789')).toBeNull()
    expect(extractIdFromText('nothing here')).toBeNull()
  })
})
