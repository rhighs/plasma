import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

let transport: ReturnType<typeof createSupercodeTransport> | undefined

export const codeIntelTransport = () => (transport ??= createSupercodeTransport())
