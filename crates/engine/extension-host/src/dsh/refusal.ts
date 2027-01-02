import { HarnessError } from '@deepseek-ai/dsh-error'

export const HOST_REFUSED = 'HOST_REFUSED'

export class HostRefusal extends HarnessError {
  constructor(readonly service: string, readonly call: string, readonly reason: string) {
    super(`${service}.${call} is refused by the Codewhale plugin host: ${reason}`, HOST_REFUSED)
    this.name = 'HostRefusal'
  }
}

export function refuse(service: string, call: string, reason: string): never {
  throw new HostRefusal(service, call, reason)
}
