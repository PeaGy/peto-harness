/** Per-turn workspace change summaries, the Session event announcing them, and the Host service serving them with their comparisons. */
import type { SessionId } from '@deepseek-ai/dsh-session/types'

/** One file changed during a turn, with line counts from git or from the whole-file captures around its file-tool edits. */
export interface WorkspaceChangedFile {
  /** Path relative to the Session working directory, or an absolute Host path outside it. */
  path: string
  /**
   * Sort key and label: the relative path inside the working directory, a
   * `../` path for repository files above it, a `~` path under the home
   * directory, otherwise the absolute path. Always slash-separated.
   */
  display: string
  /** Lines added; zero for a binary or oversized file. */
  added: number
  /** Lines deleted; zero for a binary or oversized file. */
  deleted: number
  /** Present when git reported the file as binary, or when a captured side holds a NUL byte. */
  binary?: true
  /** Present when a captured side exceeded the plugin's `maxFileBytes`; the file is listed without counts or comparison. */
  oversized?: true
}

/** Files changed during one top-level turn, kept on the Host until its Session is disposed. */
export interface WorkspaceChangesSummary {
  /** The turn whose file changes this summary describes. */
  turn: number
  /** The Session working directory `path` values are relative to, as it stood when the turn started. */
  cwd: string
  /** Changed files in `display` order, capped at the plugin's `maxFiles`. */
  files: WorkspaceChangedFile[]
  /** Complete changed-file count, including files omitted by the cap. */
  total: number
  /** Lines added over every changed file, including files omitted by the cap. */
  added: number
  /** Lines deleted over every changed file, including files omitted by the cap. */
  deleted: number
  /** Git tree ids of the turn-start and turn-end snapshots; absent when no snapshot was taken. */
  snapshot?: { before: string; after: string }
}

/** One unified-diff hunk with three context lines; every line keeps its `+`, `-`, or space prefix. */
export interface WorkspaceDiffHunk {
  /** First line of the hunk in the turn-start content, 1-based; a side without lines starts at 1 with zero lines. */
  oldStart: number
  /** Lines of the hunk taken from the turn-start content. */
  oldLines: number
  /** First line of the hunk in the turn-end content, 1-based; a side without lines starts at 1 with zero lines. */
  newStart: number
  /** Lines of the hunk taken from the turn-end content. */
  newLines: number
  /** Hunk body in order, each line prefixed with `+`, `-`, or a space. */
  lines: string[]
}

/** The comparison of one listed file's turn-start and turn-end contents, computed when asked for. */
export type WorkspaceFileDiff =
  | {
    kind: 'text'
    /** The listed file's `path`. */
    path: string
    /** The listed file's `display`. */
    display: string
    /** Whether the file existed at turn start. */
    before: boolean
    /** Whether the file existed at turn end. */
    after: boolean
    /** Hunks in file order; empty when both sides hold the same lines. */
    hunks: WorkspaceDiffHunk[]
    /** True when the line comparison exceeded the plugin's `diffTimeoutMs` and every line is shown as replaced. */
    coarse: boolean
  }
  /** A side git reported as binary or that holds a NUL byte; no lines are served. */
  | { kind: 'binary'; path: string; display: string }
  /** A side larger than the plugin's `maxFileBytes`; no lines are served. */
  | { kind: 'oversized'; path: string; display: string }

/**
 * Why undo leaves a file alone: `changed` when its content is not what the undone turns left, `oversized` when a
 * side was too large to keep, and `failed` when the write itself failed.
 */
export type WorkspaceUndoBlock = 'changed' | 'oversized' | 'failed'

/** One file undo would return to its earlier content. */
export interface WorkspaceUndoFile {
  /** Path relative to the Session working directory of the turn that first changed it, or an absolute Host path outside it. */
  path: string
  /** Label; see {@link WorkspaceChangedFile.display}. */
  display: string
  /** `restore` writes the earlier content back, also for a file deleted since; `delete` removes a file the undone turns created. */
  effect: 'restore' | 'delete'
  /** Present when undo leaves this file alone. */
  blocked?: WorkspaceUndoBlock
}

/** What returning to the start of one turn would do, over every file-tool edit from that turn onward. */
export interface WorkspaceUndoTurn {
  /** The first turn undone. */
  turn: number
  /** Files in `display` order. */
  files: WorkspaceUndoFile[]
  /** Labels of files those turns changed without a file tool, such as through a shell command; undo never touches them. */
  others: string[]
}

/** Outcome of one undo. */
export interface WorkspaceUndoResult {
  /** The first turn undone. */
  turn: number
  /** Files now at their content before that turn. */
  restored: WorkspaceUndoFile[]
  /** Files left alone, each with its `blocked` reason. */
  skipped: WorkspaceUndoFile[]
}

/** Serves the summaries and file comparisons the recorder keeps for live Sessions, and undoes file-tool edits. */
export interface WorkspaceChanges {
  /**
   * The summary announced by one `workspace/changes` event.
   * @param sessionId - the Session that appended the event.
   * @param seq - the event's sequence number.
   * @returns the summary, or undefined once its Session was disposed or when this Host never recorded it.
   */
  summary(sessionId: SessionId, seq: number): WorkspaceChangesSummary | undefined
  /**
   * Compare one listed file's contents at turn start and turn end.
   * @param sessionId - the Session that appended the event.
   * @param seq - the event's sequence number.
   * @param index - the file's index in the summary's `files`.
   * @param signal - cancels the reads.
   * @returns the comparison, or undefined once its Session was disposed, when this Host never recorded it, or when no file has that index.
   * @throws when a snapshot read fails for a live Session.
   */
  diff(sessionId: SessionId, seq: number, index: number, signal: AbortSignal): Promise<WorkspaceFileDiff | undefined>
  /**
   * List the turns whose file-tool edits can be undone.
   * @param sessionId - the Session to read.
   * @returns the turns newest first; empty when this Host recorded no undoable edit for the Session.
   */
  undoable(sessionId: SessionId): Promise<WorkspaceUndoTurn[]>
  /**
   * Return every file-tool edit from one turn onward to its content before that turn, and tell the Session's agent
   * which files changed. The conversation itself is not rewound.
   * @param sessionId - the Session whose edits are undone.
   * @param turn - the first turn to undo, as listed by {@link undoable}.
   * @returns the outcome, `busy` while a turn is open, or undefined when the turn is not listed.
   */
  undo(sessionId: SessionId, turn: number): Promise<WorkspaceUndoResult | 'busy' | undefined>
}

declare module '@deepseek-ai/dsh-session/types' {
  interface SessionEventMap {
    /**
     * A completed top-level turn's changed files were summarized; the summary itself stays on the
     * Host and is served by `workspaceChanges.summary` for the event's sequence while the Session
     * lives. The latest event for one turn replaces earlier ones.
     */
    'workspace/changes': { turn: number }
  }
}

declare module '@deepseek-ai/cordis' {
  interface Context {
    /** Per-turn changed-file summaries and comparisons of live Sessions. */
    workspaceChanges: WorkspaceChanges
  }
}
