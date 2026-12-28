/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as accountDeletion from "../accountDeletion.js";
import type * as addons from "../addons.js";
import type * as auditLog from "../auditLog.js";
import type * as auth from "../auth.js";
import type * as authActions from "../authActions.js";
import type * as authWrites from "../authWrites.js";
import type * as backups from "../backups.js";
import type * as botAuthInternal from "../botAuthInternal.js";
import type * as botEvents from "../botEvents.js";
import type * as botHttp from "../botHttp.js";
import type * as botMcpHttp from "../botMcpHttp.js";
import type * as botMcpInternal from "../botMcpInternal.js";
import type * as botMcpTokens from "../botMcpTokens.js";
import type * as bots from "../bots.js";
import type * as lib_botAuth from "../lib/botAuth.js";
import type * as lib_botEvents from "../lib/botEvents.js";
import type * as lib_botFiles from "../lib/botFiles.js";
import type * as lib_botManagement from "../lib/botManagement.js";
import type * as lib_botMcpArgs from "../lib/botMcpArgs.js";
import type * as lib_botMcpAuth from "../lib/botMcpAuth.js";
import type * as lib_botMcpProtocol from "../lib/botMcpProtocol.js";
import type * as lib_botMcpRun from "../lib/botMcpRun.js";
import type * as lib_botMcpTools from "../lib/botMcpTools.js";
import type * as lib_botMcpTypes from "../lib/botMcpTypes.js";
import type * as lib_botOperations from "../lib/botOperations.js";
import type * as lib_botTemplates from "../lib/botTemplates.js";
import type * as lib_botTypes from "../lib/botTypes.js";
import type * as botRunnerHttp from "../botRunnerHttp.js";
import type * as botSchema from "../botSchema.js";
import type * as botRuntime from "../botRuntime.js";
import type * as bridge from "../bridge.js";
import type * as callStreaming from "../callStreaming.js";
import type * as calls from "../calls.js";
import type * as categories from "../categories.js";
import type * as channels from "../channels.js";
import type * as crons from "../crons.js";
import type * as devices from "../devices.js";
import type * as email from "../email.js";
import type * as encryptionKeys from "../encryptionKeys.js";
import type * as envOverrides from "../envOverrides.js";
import type * as files from "../files.js";
import type * as guestCalls from "../guestCalls.js";
import type * as http from "../http.js";
import type * as instance from "../instance.js";
import type * as inviteAllowlist from "../inviteAllowlist.js";
import type * as invites from "../invites.js";
import type * as joinAccess from "../joinAccess.js";
import type * as kanban from "../kanban.js";
import type * as kanbanCleanup from "../kanbanCleanup.js";
import type * as kanbanComments from "../kanbanComments.js";
import type * as kanbanGithub from "../kanbanGithub.js";
import type * as lib_accountNames from "../lib/accountNames.js";
import type * as lib_audit from "../lib/audit.js";
import type * as lib_auth from "../lib/auth.js";
import type * as lib_authPolicy from "../lib/authPolicy.js";
import type * as lib_bans from "../lib/bans.js";
import type * as lib_calls from "../lib/calls.js";
import type * as lib_channelHelpers from "../lib/channelHelpers.js";
import type * as lib_channels from "../lib/channels.js";
import type * as lib_coolifyUpdates from "../lib/coolifyUpdates.js";
import type * as lib_crypto from "../lib/crypto.js";
import type * as lib_ekm from "../lib/ekm.js";
import type * as lib_email from "../lib/email.js";
import type * as lib_env from "../lib/env.js";
import type * as lib_envCatalog from "../lib/envCatalog.js";
import type * as lib_envCatalogAuth from "../lib/envCatalogAuth.js";
import type * as lib_envCatalogDeployment from "../lib/envCatalogDeployment.js";
import type * as lib_envCatalogInstance from "../lib/envCatalogInstance.js";
import type * as lib_envOverrides from "../lib/envOverrides.js";
import type * as lib_freeze from "../lib/freeze.js";
import type * as lib_functions from "../lib/functions.js";
import type * as lib_guestCalls from "../lib/guestCalls.js";
import type * as lib_scheduledCalls from "../lib/scheduledCalls.js";
import type * as lib_summaryEndpoint from "../lib/summaryEndpoint.js";
import type * as lib_transcription from "../lib/transcription.js";
import type * as lib_transcriptionToken from "../lib/transcriptionToken.js";
import type * as lib_fileTokens from "../lib/fileTokens.js";
import type * as lib_instance from "../lib/instance.js";
import type * as lib_inviteAccess from "../lib/inviteAccess.js";
import type * as lib_inviteEmail from "../lib/inviteEmail.js";
import type * as lib_inviteState from "../lib/inviteState.js";
import type * as lib_joinCodes from "../lib/joinCodes.js";
import type * as lib_kanban from "../lib/kanban.js";
import type * as lib_kanbanCards from "../lib/kanbanCards.js";
import type * as lib_license from "../lib/license.js";
import type * as lib_licenseActivity from "../lib/licenseActivity.js";
import type * as lib_licenseAuthority from "../lib/licenseAuthority.js";
import type * as lib_licenseProof from "../lib/licenseProof.js";
import type * as lib_memberCount from "../lib/memberCount.js";
import type * as lib_memberRoles from "../lib/memberRoles.js";
import type * as lib_membership from "../lib/membership.js";
import type * as lib_messageRecipients from "../lib/messageRecipients.js";
import type * as lib_nativeAuth from "../lib/nativeAuth.js";
import type * as lib_oidc from "../lib/oidc.js";
import type * as lib_overrides from "../lib/overrides.js";
import type * as lib_ownerLiveness from "../lib/ownerLiveness.js";
import type * as lib_owners from "../lib/owners.js";
import type * as lib_permissions from "../lib/permissions.js";
import type * as lib_pushRelay from "../lib/pushRelay.js";
import type * as lib_rateLimit from "../lib/rateLimit.js";
import type * as lib_sealed from "../lib/sealed.js";
import type * as lib_setupToken from "../lib/setupToken.js";
import type * as lib_sse from "../lib/sse.js";
import type * as lib_threadInbox from "../lib/threadInbox.js";
import type * as lib_threadParticipants from "../lib/threadParticipants.js";
import type * as lib_types from "../lib/types.js";
import type * as lib_webPush from "../lib/webPush.js";
import type * as lib_webhookAuth from "../lib/webhookAuth.js";
import type * as lib_workspaceNotes from "../lib/workspaceNotes.js";
import type * as lib_workspaceNotesMutations from "../lib/workspaceNotesMutations.js";
import type * as license from "../license.js";
import type * as licenseActions from "../licenseActions.js";
import type * as licenseUsage from "../licenseUsage.js";
import type * as licenseUsageActions from "../licenseUsageActions.js";
import type * as maintenance from "../maintenance.js";
import type * as members from "../members.js";
import type * as messages from "../messages.js";
import type * as nativeAuth from "../nativeAuth.js";
import type * as nativeAuthHandoff from "../nativeAuthHandoff.js";
import type * as notes from "../notes.js";
import type * as notifications from "../notifications.js";
import type * as owners from "../owners.js";
import type * as presence from "../presence.js";
import type * as rateLimits from "../rateLimits.js";
import type * as reactions from "../reactions.js";
import type * as readStates from "../readStates.js";
import type * as roles from "../roles.js";
import type * as scheduledCalls from "../scheduledCalls.js";
import type * as server from "../server.js";
import type * as setup from "../setup.js";
import type * as setupState from "../setupState.js";
import type * as transcription from "../transcription.js";
import type * as transcriptionActions from "../transcriptionActions.js";
import type * as transcriptionCleanup from "../transcriptionCleanup.js";
import type * as transcriptionHttp from "../transcriptionHttp.js";
import type * as turn from "../turn.js";
import type * as typing from "../typing.js";
import type * as updates from "../updates.js";
import type * as webhookHttp from "../webhookHttp.js";
import type * as webhookIngest from "../webhookIngest.js";
import type * as webhookSchema from "../webhookSchema.js";
import type * as webhooks from "../webhooks.js";
import type * as workspaceNotes from "../workspaceNotes.js";
import type * as workspaceNotesCleanup from "../workspaceNotesCleanup.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";

declare const fullApi: ApiFromModules<{
  accountDeletion: typeof accountDeletion;
  auditLog: typeof auditLog;
  auth: typeof auth;
  authActions: typeof authActions;
  authWrites: typeof authWrites;
  backups: typeof backups;
  botAuthInternal: typeof botAuthInternal;
  botEvents: typeof botEvents;
  botHttp: typeof botHttp;
  botMcpHttp: typeof botMcpHttp;
  botMcpInternal: typeof botMcpInternal;
  botMcpTokens: typeof botMcpTokens;
  botRunnerHttp: typeof botRunnerHttp;
  botSchema: typeof botSchema;
  botRuntime: typeof botRuntime;
  bots: typeof bots;
  bridge: typeof bridge;
  callStreaming: typeof callStreaming;
  calls: typeof calls;
  categories: typeof categories;
  channels: typeof channels;
  crons: typeof crons;
  devices: typeof devices;
  email: typeof email;
  encryptionKeys: typeof encryptionKeys;
  envOverrides: typeof envOverrides;
  files: typeof files;
  http: typeof http;
  instance: typeof instance;
  inviteAllowlist: typeof inviteAllowlist;
  invites: typeof invites;
  joinAccess: typeof joinAccess;
  kanban: typeof kanban;
  kanbanCleanup: typeof kanbanCleanup;
  kanbanComments: typeof kanbanComments;
  kanbanGithub: typeof kanbanGithub;
  "lib/accountNames": typeof lib_accountNames;
  "lib/botAuth": typeof lib_botAuth;
  "lib/botEvents": typeof lib_botEvents;
  "lib/botFiles": typeof lib_botFiles;
  "lib/botManagement": typeof lib_botManagement;
  "lib/botMcpArgs": typeof lib_botMcpArgs;
  "lib/botMcpAuth": typeof lib_botMcpAuth;
  "lib/botMcpProtocol": typeof lib_botMcpProtocol;
  "lib/botMcpRun": typeof lib_botMcpRun;
  "lib/botMcpTools": typeof lib_botMcpTools;
  "lib/botMcpTypes": typeof lib_botMcpTypes;
  "lib/botOperations": typeof lib_botOperations;
  "lib/botTemplates": typeof lib_botTemplates;
  "lib/botTypes": typeof lib_botTypes;
  "lib/audit": typeof lib_audit;
  "lib/auth": typeof lib_auth;
  "lib/authPolicy": typeof lib_authPolicy;
  "lib/bans": typeof lib_bans;
  "lib/calls": typeof lib_calls;
  "lib/channelHelpers": typeof lib_channelHelpers;
  "lib/channels": typeof lib_channels;
  "lib/coolifyUpdates": typeof lib_coolifyUpdates;
  "lib/crypto": typeof lib_crypto;
  "lib/ekm": typeof lib_ekm;
  "lib/email": typeof lib_email;
  "lib/env": typeof lib_env;
  "lib/envCatalog": typeof lib_envCatalog;
  "lib/envCatalogAuth": typeof lib_envCatalogAuth;
  "lib/envCatalogDeployment": typeof lib_envCatalogDeployment;
  "lib/envCatalogInstance": typeof lib_envCatalogInstance;
  "lib/envOverrides": typeof lib_envOverrides;
  "lib/fileTokens": typeof lib_fileTokens;
  "lib/freeze": typeof lib_freeze;
  "lib/functions": typeof lib_functions;
  "lib/instance": typeof lib_instance;
  "lib/inviteAccess": typeof lib_inviteAccess;
  "lib/inviteEmail": typeof lib_inviteEmail;
  "lib/inviteState": typeof lib_inviteState;
  "lib/joinCodes": typeof lib_joinCodes;
  "lib/kanban": typeof lib_kanban;
  "lib/kanbanCards": typeof lib_kanbanCards;
  "lib/license": typeof lib_license;
  "lib/licenseActivity": typeof lib_licenseActivity;
  "lib/licenseAuthority": typeof lib_licenseAuthority;
  "lib/licenseProof": typeof lib_licenseProof;
  "lib/memberCount": typeof lib_memberCount;
  "lib/memberRoles": typeof lib_memberRoles;
  "lib/membership": typeof lib_membership;
  "lib/messageRecipients": typeof lib_messageRecipients;
  "lib/nativeAuth": typeof lib_nativeAuth;
  "lib/oidc": typeof lib_oidc;
  "lib/overrides": typeof lib_overrides;
  "lib/ownerLiveness": typeof lib_ownerLiveness;
  "lib/owners": typeof lib_owners;
  "lib/permissions": typeof lib_permissions;
  "lib/pushRelay": typeof lib_pushRelay;
  "lib/rateLimit": typeof lib_rateLimit;
  "lib/sealed": typeof lib_sealed;
  "lib/setupToken": typeof lib_setupToken;
  "lib/sse": typeof lib_sse;
  "lib/threadInbox": typeof lib_threadInbox;
  "lib/threadParticipants": typeof lib_threadParticipants;
  "lib/types": typeof lib_types;
  "lib/webPush": typeof lib_webPush;
  "lib/webhookAuth": typeof lib_webhookAuth;
  "lib/workspaceNotes": typeof lib_workspaceNotes;
  "lib/workspaceNotesMutations": typeof lib_workspaceNotesMutations;
  license: typeof license;
  licenseActions: typeof licenseActions;
  licenseUsage: typeof licenseUsage;
  licenseUsageActions: typeof licenseUsageActions;
  maintenance: typeof maintenance;
  members: typeof members;
  messages: typeof messages;
  nativeAuth: typeof nativeAuth;
  nativeAuthHandoff: typeof nativeAuthHandoff;
  notes: typeof notes;
  notifications: typeof notifications;
  owners: typeof owners;
  presence: typeof presence;
  rateLimits: typeof rateLimits;
  reactions: typeof reactions;
  readStates: typeof readStates;
  roles: typeof roles;
  server: typeof server;
  setup: typeof setup;
  setupState: typeof setupState;
  turn: typeof turn;
  typing: typeof typing;
  updates: typeof updates;
  webhookHttp: typeof webhookHttp;
  webhookIngest: typeof webhookIngest;
  webhookSchema: typeof webhookSchema;
  webhooks: typeof webhooks;
  workspaceNotes: typeof workspaceNotes;
  workspaceNotesCleanup: typeof workspaceNotesCleanup;
  addons: typeof addons;
  guestCalls: typeof guestCalls;
  scheduledCalls: typeof scheduledCalls;
  transcription: typeof transcription;
  transcriptionActions: typeof transcriptionActions;
  transcriptionCleanup: typeof transcriptionCleanup;
  transcriptionHttp: typeof transcriptionHttp;
  lib_guestCalls: typeof lib_guestCalls;
  lib_scheduledCalls: typeof lib_scheduledCalls;
  lib_summaryEndpoint: typeof lib_summaryEndpoint;
  lib_transcription: typeof lib_transcription;
  lib_transcriptionToken: typeof lib_transcriptionToken;
}>;

/**
 * A utility for referencing Convex functions in your app's public API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = api.myModule.myFunction;
 * ```
 */
export declare const api: FilterApi<
  typeof fullApi,
  FunctionReference<any, "public">
>;

/**
 * A utility for referencing Convex functions in your app's internal API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = internal.myModule.myFunction;
 * ```
 */
export declare const internal: FilterApi<
  typeof fullApi,
  FunctionReference<any, "internal">
>;

export declare const components: {
  betterAuth: import("@convex-dev/better-auth/_generated/component.js").ComponentApi<"betterAuth">;
};
