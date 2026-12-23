import type { TextInputProps } from 'react-native'

import { isTablet } from '@/state/settings'

/** On the iPad the number pad is a bubble that hides the sheet around the field. */
export const digits: TextInputProps['keyboardType'] = isTablet ? 'numbers-and-punctuation' : 'number-pad'
