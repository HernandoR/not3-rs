import { TRIAGE_PROMPT_FILE_NAME } from "@t3tools/contracts";
import { REPOSITORY_URL } from "./brand.ts";

const PLAYBOOK_LINK_START = `[${TRIAGE_PROMPT_FILE_NAME}](`;

/** A draft is a triage draft while its message still links the playbook file. */
export const isTriagePrompt = (prompt: string) => prompt.includes(PLAYBOOK_LINK_START);

/** Older remote servers can still supply a playbook that offers to publish via gh.
 * Keep the user's submission step explicit in the editable draft on every machine. */
export function manualTriagePrompt(preparedPrompt: string): string {
  return `${preparedPrompt.trimEnd()} For a bug report, give me a clickable GitHub link with a prefilled, redacted body. Use ${REPOSITORY_URL}/issues/new for the desktop app. Omit raw logs, credentials, and private paths. I will submit it manually. Never post issues or comments on my behalf. `;
}

// `serializeComposerFileLink` encodes `)` and whitespace, so the first `)` closes the link.
const playbookLinkEnd = (text: string, start: number) => {
  const close = text.indexOf(")", start + PLAYBOOK_LINK_START.length);
  return close === -1 ? null : close + 1;
};

/**
 * Moves a triage draft to the session another machine prepared: each playbook
 * link in `prompt` becomes the link in `preparedPrompt`, and the rest of the
 * text stays. A prompt without the link comes back unchanged.
 */
export function replaceTriagePlaybookLink(prompt: string, preparedPrompt: string): string {
  const preparedStart = preparedPrompt.indexOf(PLAYBOOK_LINK_START);
  const preparedEnd = preparedStart === -1 ? null : playbookLinkEnd(preparedPrompt, preparedStart);
  if (preparedEnd === null) return prompt;
  const link = preparedPrompt.slice(preparedStart, preparedEnd);
  let next = "";
  let cursor = 0;
  while (true) {
    const start = prompt.indexOf(PLAYBOOK_LINK_START, cursor);
    const end = start === -1 ? null : playbookLinkEnd(prompt, start);
    if (end === null) return next + prompt.slice(cursor);
    next += prompt.slice(cursor, start) + link;
    cursor = end;
  }
}
