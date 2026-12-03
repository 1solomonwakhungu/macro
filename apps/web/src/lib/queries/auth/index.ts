// Re-export user context hooks for backwards compatibility
export {
  useIsAuthenticated,
  useUserId,
  useUserInfo,
} from '@core/context/user';
export {
  type GithubLink,
  type GithubLinkStatus,
  githubLinkAuthorizationUrl,
  invalidateGithubLinkStatus,
  readGithubLinkStatus,
  useGithubLinkStatusQuery,
  useInitGithubLinkMutation,
  useReauthenticateGithubMutation,
} from './github-link';
export { useInitGmailLink } from './gmail-link';
export { authKeys } from './keys';
export type { UserInfoData } from './user-info';
export {
  useSetUserLanguageMutation,
  useUserLanguageQuery,
} from './user-language';
export {
  normalizeUserNameQueryId,
  useUserNames,
} from './user-names';
export { invalidateUserQuota } from './user-quota';
