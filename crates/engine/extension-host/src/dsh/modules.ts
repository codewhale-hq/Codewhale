import * as cordis from '@deepseek-ai/cordis'
import cordisGroup from '@deepseek-ai/cordis-plugin-group'
import * as cordisInclude from '@deepseek-ai/cordis-plugin-include'
import * as cordisLoader from '@deepseek-ai/cordis-plugin-loader'
import * as cordisTimer from '@deepseek-ai/cordis-plugin-timer'
import * as cosmokit from '@deepseek-ai/cosmokit'
import * as schemastery from '@deepseek-ai/schemastery'
import * as dshAgent from '@deepseek-ai/dsh-agent'
import * as dshAtomicWrite from '@deepseek-ai/dsh-atomic-write'
import * as dshAuxiliaryModel from '@deepseek-ai/dsh-auxiliary-model'
import * as dshBrand from '@deepseek-ai/dsh-brand'
import * as dshCommands from '@deepseek-ai/dsh-commands'
import * as dshCredentials from '@deepseek-ai/dsh-credentials'
import * as dshDeepseekAuth from '@deepseek-ai/dsh-deepseek-auth'
import * as dshError from '@deepseek-ai/dsh-error'
import * as dshHomePaths from '@deepseek-ai/dsh-home-paths'
import * as dshLlm from '@deepseek-ai/dsh-llm'
import * as dshOutputRetention from '@deepseek-ai/dsh-output-retention'
import * as dshScope from '@deepseek-ai/dsh-scope'
import * as dshSession from '@deepseek-ai/dsh-session'
import * as dshSessionData from '@deepseek-ai/dsh-session-data'
import * as dshSettings from '@deepseek-ai/dsh-settings'
import * as dshSkill from '@deepseek-ai/dsh-skill'
import * as dshStorage from '@deepseek-ai/dsh-storage'
import * as dshStorageDomain from '@deepseek-ai/dsh-storage-domain'
import * as dshSubagent from '@deepseek-ai/dsh-subagent'
import * as dshSubprocess from '@deepseek-ai/dsh-subprocess'
import * as dshSystemPrompt from '@deepseek-ai/dsh-system-prompt'
import * as dshTimeout from '@deepseek-ai/dsh-timeout'
import * as dshTools from '@deepseek-ai/dsh-tools'
import * as dshTypertProtocol from '@deepseek-ai/dsh-typert-protocol'
import * as dshUserApproval from '@deepseek-ai/dsh-user-approval'
import * as dshUserQuestions from '@deepseek-ai/dsh-user-questions'
import * as dshUtilCrypto from '@deepseek-ai/dsh-util-crypto'
import * as dshUtilValues from '@deepseek-ai/dsh-util-values'
import * as dshWorkspace from '@deepseek-ai/dsh-workspace'
import { mountReviewedComposition, mountReviewedPreset } from './composition.ts'
import * as confined from './confined-modules.ts'
import * as earlier from './earlier-line.ts'

export type ModuleNamespace = Record<string, unknown>

const over = (...layers: object[]): ModuleNamespace => Object.freeze(Object.assign(Object.create(null), ...layers))

export const HOST_MODULES: Readonly<Record<string, ModuleNamespace>> = Object.freeze({
  '@codewhale/dsh-composition': over({ mountReviewedComposition, mountReviewedPreset }),
  '@deepseek-ai/cordis': over(cordis),
  '@deepseek-ai/cordis-plugin-group': over({ default: cordisGroup }),
  '@deepseek-ai/cordis-plugin-include': over(cordisInclude),
  '@deepseek-ai/cordis-plugin-loader': over(cordisLoader),
  '@deepseek-ai/cordis-plugin-timer': over(cordisTimer),
  '@deepseek-ai/cosmokit': over(cosmokit),
  '@deepseek-ai/dsh-agent': over(earlier.agent, dshAgent, confined.agent),
  '@deepseek-ai/dsh-app-boot': over(confined.appBoot),
  '@deepseek-ai/dsh-atomic-write': over(dshAtomicWrite, confined.atomicWrite),
  '@deepseek-ai/dsh-auxiliary-model': over(dshAuxiliaryModel),
  '@deepseek-ai/dsh-brand': over(dshBrand),
  '@deepseek-ai/dsh-browser-use/brand': earlier.brands,
  '@deepseek-ai/dsh-commands': over(dshCommands),
  '@deepseek-ai/dsh-commands/brand': earlier.brands,
  '@deepseek-ai/dsh-computer-use/brand': earlier.brands,
  '@deepseek-ai/dsh-credentials': over(earlier.credentials, dshCredentials),
  '@deepseek-ai/dsh-deepseek-auth': over(dshDeepseekAuth),
  '@deepseek-ai/dsh-error': over(dshError),
  '@deepseek-ai/dsh-home-paths': over(dshHomePaths, confined.homePaths),
  '@deepseek-ai/dsh-jobs/brand': earlier.brands,
  '@deepseek-ai/dsh-llm': over(earlier.llm, dshLlm),
  '@deepseek-ai/dsh-llm/brand': earlier.brands,
  '@deepseek-ai/dsh-output-retention': over(dshOutputRetention),
  '@deepseek-ai/dsh-scope': over(dshScope),
  '@deepseek-ai/dsh-session': over(dshSession),
  '@deepseek-ai/dsh-session-data': over(dshSessionData),
  '@deepseek-ai/dsh-session/surface': earlier.sessionSurface,
  '@deepseek-ai/dsh-settings': over(earlier.settings, dshSettings),
  '@deepseek-ai/dsh-skill': over(earlier.skill, dshSkill),
  '@deepseek-ai/dsh-storage': over(dshStorage),
  '@deepseek-ai/dsh-storage-domain': over(dshStorageDomain),
  '@deepseek-ai/dsh-subagent': over(earlier.subagent, dshSubagent, confined.subagent),
  '@deepseek-ai/dsh-subprocess': over(dshSubprocess),
  '@deepseek-ai/dsh-system-prompt': over(dshSystemPrompt),
  '@deepseek-ai/dsh-timeout': over(dshTimeout),
  '@deepseek-ai/dsh-tools': over(earlier.tools, dshTools),
  '@deepseek-ai/dsh-typert-protocol': over(dshTypertProtocol),
  '@deepseek-ai/dsh-user-approval': over(dshUserApproval, confined.userApproval),
  '@deepseek-ai/dsh-user-questions': over(dshUserQuestions),
  '@deepseek-ai/dsh-util-crypto': over(dshUtilCrypto),
  '@deepseek-ai/dsh-util-values': over(dshUtilValues),
  '@deepseek-ai/dsh-workspace': over(dshWorkspace),
  '@deepseek-ai/schemastery': over(schemastery),
  cosmokit: over(cosmokit),
})
