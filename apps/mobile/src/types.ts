export type Session = { baseUrl: string; token: string; label: string; environmentId: string };
export type Thread = { id: string; title: string; project: string };
export type Conversation = {
  messages: { id: string; role: string; text: string }[];
  approvals: { id: string; title: string; detail: string }[];
};
export interface MobileClient {
  listThreads(): Promise<Thread[]>;
  readThread(id: string): Promise<Conversation>;
  send(id: string, text: string): Promise<void>;
  approve(id: string, requestId: string, allow: boolean): Promise<void>;
  close(): void;
}
export type PairProps = {
  onPair: (host: string, code: string) => void;
  onFeedback: () => void;
  busy: boolean;
  error: string | null;
};
export type WorkspaceProps = {
  session: Session;
  threads: Thread[];
  selectedId: string | null;
  conversation: Conversation | null;
  loading: boolean;
  busy: boolean;
  error: string | null;
  onSelect: (id: string | null) => void;
  onRefresh: () => void;
  onFeedback: () => void;
  onDisconnect: () => void;
  drafts: Map<string, string>;
  onDraft: (id: string, text: string) => void;
  onSend: (id: string) => Promise<boolean>;
  onApprove: (id: string, requestId: string, allow: boolean) => void;
};
