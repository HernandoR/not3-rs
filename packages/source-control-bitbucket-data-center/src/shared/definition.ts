import {
  makeProviderSettingsSchema,
  SettingsSecretValue,
  SourceControlProviderKind,
  TrimmedString,
} from "@t3tools/contracts";
import {
  buildCommitUrl,
  type ChangeRequestHostIdentity,
  type ChangeRequestLink,
  type ChangeRequestProjectIdentity,
  type CommitLink,
  defineSourceControl,
  isChangeRequestAuthorityOfProject,
  projectChangeRequestHost,
} from "@t3tools/source-control-core/shared/definition";
import { parseUrl } from "@t3tools/shared/url";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

import { icon } from "./icon.ts";
import {
  canonicalRepositoryName,
  httpCloneUrl,
  parseHttpClonePath,
  parseRepositoryPath,
  parseWebPath,
  repositoryName,
  repositoryWebPath,
} from "./repositoryAddress.ts";

const KIND = SourceControlProviderKind.make("bitbucket-data-center");
const COMMIT_PAGE = /^\/(?:commits|pull-requests\/\d+\/commits)\/([0-9a-f]{40}|[0-9a-f]{64})\/?$/iu;
const KEY = /^([^/]+)(\/.+)$/u;

function isCloud(hostname: string): boolean {
  return /(?:^|\.)bitbucket\.org\.?(?::\d+)?$/iu.test(hostname);
}

/** Match Ferrum's server boundary, including the optional context path. */
function serverAddress(value: string): string | null {
  const text = value.trim();
  if (!text) return "";
  if (/^\/|^https?:\/(?!\/)|^https?:\/{3}/iu.test(text)) return null;
  if (/[?#@\\\s]/u.test(text) || /(?:^|\/)(?:\.|%2e){1,2}(?:\/|$)|%2f|%5c/iu.test(text))
    return null;
  const url = httpUrl(text.includes("://") ? text : `https://${text}`);
  if (!url || url.username || url.password || isCloud(url.hostname)) return null;
  const loopback = url.hostname === "[::1]" || /^127(?:\.\d+){3}$/u.test(url.hostname);
  if (url.protocol === "http:" && !loopback) return null;
  return `${url.origin}${url.pathname.replace(/\/+$/u, "")}`;
}

function normalizeRepositoryInput(value: string): string | null {
  const url = parseUrl(value);
  if (!url) {
    if (value.includes("://") || /[?#]/u.test(value)) return null;
    return value.includes("@") && !/^git@[^:/@]+:[^@]+$/u.test(value) ? null : value;
  }
  if (url.protocol === "https:" || url.protocol === "http:") {
    return httpCloneUrl(url, true) ?? `${url.origin}${url.pathname}`;
  }
  if (url.protocol !== "ssh:") return null;
  url.password = "";
  url.search = "";
  url.hash = "";
  return url.href;
}

export const settings = makeProviderSettingsSchema(
  {
    serverUrl: TrimmedString.check(
      Schema.makeFilter((value) => serverAddress(value) !== null),
    ).pipe(
      Schema.withDecodingDefault(Effect.succeed("")),
      Schema.annotateKey({
        title: "Server URL",
        description: "Include the base path. Changing the server URL clears the access token.",
        providerSettingsForm: { placeholder: "https://bitbucket.example.com" },
      }),
    ),
    accessToken: SettingsSecretValue.pipe(
      Schema.withDecodingDefault(Effect.succeed("")),
      Schema.annotateKey({
        title: "Access token",
        description: "Use a Bitbucket HTTP access token with repository read access.",
        providerSettingsForm: { control: "password" },
      }),
    ),
  },
  { order: ["serverUrl", "accessToken"] },
);
export type BitbucketDataCenterSettings = typeof settings.Type;

/** `bitbucket.org` is Bitbucket Cloud, which has another API. */
function namesBitbucket(hostname: string): boolean {
  const labels = hostname.toLowerCase().split(".");
  return labels.includes("bitbucket") && !isCloud(hostname);
}

function httpUrl(value: string | undefined): URL | null {
  const url = parseUrl(value ?? "");
  return url?.protocol === "https:" || url?.protocol === "http:" ? url : null;
}

/** The repository's browser URL, which the server resolves from the configured server URL. */
function resolvedWeb(identity: ChangeRequestHostIdentity) {
  const url = httpUrl(identity?.webUrl);
  const repository = url && parseWebPath(url.pathname);
  return url && repository ? { host: url.host.toLowerCase(), repository } : null;
}

/** A server's identity includes its port, which only its web URL or an HTTP remote names. */
function changeRequestHost(identity: ChangeRequestHostIdentity): string {
  return (
    resolvedWeb(identity)?.host ??
    httpUrl(identity?.locator?.remoteUrl)?.host.toLowerCase() ??
    projectChangeRequestHost(identity, KIND)
  );
}

/**
 * One key for the browser, HTTP and SSH spellings. The browser's path is Bitbucket's own on any
 * host, but `/scm/` could be a group elsewhere, so it counts only on a host named after Bitbucket.
 */
function canonicalRepositoryKey(key: string): string | null {
  const [, host = "", path = ""] = KEY.exec(key) ?? [];
  const repository = parseWebPath(path) ?? (namesBitbucket(host) ? parseHttpClonePath(path) : null);
  return repository === null ? null : `${host}/${canonicalRepositoryName(repository)}`;
}

function isOnHost(
  identity: ChangeRequestProjectIdentity,
  link: ChangeRequestLink | CommitLink,
): boolean {
  const web = resolvedWeb(identity);
  if (web !== null) return web.host === (link.authority ?? link.host).toLowerCase();
  if (!isChangeRequestAuthorityOfProject(identity, link)) return false;
  return [link.host, link.authority].includes(changeRequestHost(identity));
}

/** The repository's browser URL, from an HTTP remote when the server has not resolved one. */
function repositoryWebUrl(input: {
  readonly host: string;
  readonly repository: string;
  readonly remoteUrl?: string | undefined;
  readonly webUrl?: string | undefined;
}): string | null {
  if (input.webUrl) {
    const url = httpUrl(input.webUrl);
    const page = url && parseWebPath(url.pathname);
    return url && page ? `${url.origin}${page.webPath}` : null;
  }
  const repository = parseRepositoryPath(input.repository);
  if (repository === null) return null;
  const remote = httpUrl(input.remoteUrl);
  const onHost =
    remote !== null && [remote.host, remote.hostname].includes(input.host.toLowerCase());
  const mount = onHost ? (parseHttpClonePath(remote.pathname)?.mount ?? "") : repository.mount;
  return `${onHost ? remote.origin : `https://${input.host}`}${repositoryWebPath({ ...repository, mount })}`;
}

export const definition = defineSourceControl({
  kind: KIND,
  label: "Bitbucket Data Center",
  pickerLabel: "Bitbucket Data Center",
  icon,
  searchKeywords: ["stash", "bitbucket server", "self-hosted"],
  changeRequest: {
    shortLabel: "PR",
    shortLabelWithArticle: "a PR",
    singular: "pull request",
    plural: "pull requests",
  },
  repositoryPathHint: "PROJECT/repository",
  repositoryOnly: true,
  normalizeRepositoryInput,
  issueScope: () => null,
  // Every server is self-hosted.
  publicHost: null,
  publishDescription: "Your Bitbucket server",
  publishHost: (signedInHost) => signedInHost ?? "your server",
  newRepositoryOwner: () => null,
  defaultCloneTransport: "ssh",
  changeRequestUrl: () => null,
  parseChangeRequestUrl: () => null,
  commitUrl: (input) => {
    const webUrl = repositoryWebUrl(input);
    return webUrl === null ? null : buildCommitUrl({ ...input, webUrl }, "commits");
  },
  parseCommitUrl: (url) => {
    if ((url.protocol !== "https:" && url.protocol !== "http:") || isCloud(url.hostname))
      return null;
    const page = parseWebPath(url.pathname);
    const sha = COMMIT_PAGE.exec(page?.rest ?? "")?.[1];
    return page && sha
      ? {
          host: url.hostname.toLowerCase(),
          authority: url.host.toLowerCase(),
          repository: canonicalRepositoryName(page),
          sha: sha.toLowerCase(),
        }
      : null;
  },
  // Git cannot clone the browser's address, so this is the HTTP clone URL.
  repositoryUrlFromPage: httpCloneUrl,
  changeRequestUrlFromReferenceAutolink: () => null,
  changeRequestActions: new Set<never>(),
  checkoutCommand: () => null,
  authorProfileUrl: () => null,
  reviewSummaryRequired: () => false,
  checkoutCommandArgument: () => null,
  isChangeRequestReference: () => false,
  checkoutChangeRequestHost: () => null,
  recognizeRemote: ({ remoteUrl, host, hostname }) => {
    if (!namesBitbucket(hostname)) return null;
    const url = httpUrl(remoteUrl);
    const path = url?.pathname ?? "/";
    const repository = parseWebPath(path) ?? parseHttpClonePath(path);
    // Without `/scm/`, an HTTP clone URL is a proxy for Bitbucket Cloud, which keeps that kind.
    return path !== "/" && repository === null
      ? null
      : {
          kind: KIND,
          name: "Bitbucket Data Center",
          baseUrl: url ? `${url.origin}${repository?.mount ?? ""}` : `https://${host}`,
        };
  },
  canonicalRepositoryKey,
  changeRequestHost,
  repositorySelector: ({ displayName, owner, name }) => {
    const path = displayName || (owner && name ? `${owner}/${name}` : "");
    const repository = parseRepositoryPath(path);
    return repository === null ? path || null : repositoryName(repository);
  },
  isChangeRequestInRepository: (identity, link) => {
    if (!("sha" in link) || !isOnHost(identity, link)) return false;
    const repository =
      resolvedWeb(identity)?.repository ?? parseRepositoryPath(identity.displayName ?? "");
    return repository !== null && canonicalRepositoryName(repository) === link.repository;
  },
  canReadChangeRequestOnHost: () => false,
  settings,
  secretScopeField: "serverUrl",
  settingsPatch: (saved, changed) => {
    const previous = typeof saved.serverUrl === "string" ? serverAddress(saved.serverUrl) : "";
    if (typeof changed.serverUrl !== "string") {
      // Bind a credential edit to the address shown here even if another client changes the host.
      if (!("accessToken" in changed)) return changed;
      return previous ? { ...changed, serverUrl: previous } : {};
    }
    const serverUrl = serverAddress(changed.serverUrl);
    if (serverUrl === null) return {};
    // A token or secret reference is bound to one server, including its context path.
    return serverUrl && serverUrl === previous
      ? { ...changed, serverUrl }
      : { ...changed, serverUrl, accessToken: "" };
  },
});
