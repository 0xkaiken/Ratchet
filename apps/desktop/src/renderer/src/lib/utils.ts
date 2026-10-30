import { type ClassValue, clsx } from 'clsx'
import { twMerge } from 'tailwind-merge'

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs))
}

/** Ids are shown as their first 8 characters (full id on hover). */
export const shortId = (id: string): string => id.slice(0, 8)
