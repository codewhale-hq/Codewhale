import { AsyncLocalStorage } from 'node:async_hooks'
import type { OwnerRecord } from './root.ts'

export const ownerStorage = new AsyncLocalStorage<OwnerRecord>()
