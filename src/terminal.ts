import { TerminalContext } from "./chat/context";
import type { AgentChatConfig } from "./chat/pane";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { Terminal } from "xterm";
import type { IDisposable, ITheme } from "xterm";
import { FitAddon } from "xterm-addon-fit";
import { ImageAddon } from "xterm-addon-image";
import type { SearchAddon } from "xterm-addon-search";
import { Unicode11Addon } from "xterm-addon-unicode11";
import { enableLinks } from "./links";
import { attachMouseIntegration } from "./mouse-integration";
import { IS_WINDOWS } from "./platform";
import { createSearchAddon } from "./search";
import type { TabSummaryConfig } from "./tab-summary";
import type { CommandSuggestConfig } from "./command-suggest";

// ── Types ────────────────────────────────────────────────────────────────────

export interface AppConfig {
  font: { family: string; size: number };
  terminal: { close_on_exit: boolean };
  theme: Record<string, string>;
  shell_name: string;
  config_path: string;
  warning: string | null;
  /** Ask AI (Cmd+I) を出すか (ai.ts) */
  ai_enabled: boolean;
  /** タブ名と要約の自動生成 (tab-summary.ts) */
  tab_summary: TabSummaryConfig;
  command_suggest: CommandSuggestConfig;
  agent_chat: AgentChatConfig;
  /** ターミナル領域をペインに分割する境目 (pane-layout.ts の gridFor) */
  panes: { column_breakpoints: number[]; row_breakpoints: number[] };
  home_directory: string;
}

export interface Session {
  id: number;
  context: TerminalContext;
  terminal: Terminal;
  fitAddon: FitAddon;
  /** Cmd+F の検索。検索バー (search.ts) から使う */
  search: SearchAddon;
  /** URL の Cmd+クリックの登録。タブを閉じる時に解除する */
  links: IDisposable;
  /** Mouse integration の ON / OFF の対象への登録 (mouse-integration.ts)。タブを閉じる時に解除する */
  mouse: IDisposable;
  closeOnExit: boolean;
  /** このタブで一度でもユーザーの入力を受けたか。終了時に閉じるかの判定に使う */
  userInteracted: boolean;
  /** シェルの終了を処理済みか。終了の通知が 2 回届いても 1 回だけ扱う */
  exited: boolean;
  /** シェルが終了した時に呼ぶ。setSessionExitHandler で登録する */
  onExit?: () => void;
}

const DEFAULT_THEME: ITheme = {
  // タブバーと同じ色。ウインドウ全体をこの色で塗って継ぎ目を無くす
  background: "#111111",
  foreground: "#e6e6e6",
  cursor: "#ffffff",
  selectionBackground: "#3a4a6b",
  // black は罫線やコメントに使われる。#111 の上で潰れない程度に浮かせる
  black: "#4d4d4d",
  red: "#ff5f5a",
  green: "#38e07b",
  yellow: "#ffd23f",
  blue: "#4fa8ff",
  magenta: "#ff6ac1",
  cyan: "#34e2e2",
  white: "#d8d8d8",
  brightBlack: "#6f6f6f",
  brightRed: "#ff8a85",
  brightGreen: "#6bff9e",
  brightYellow: "#ffe066",
  brightBlue: "#7cc4ff",
  brightMagenta: "#ff96d8",
  brightCyan: "#66f4f4",
  brightWhite: "#ffffff",
};

// ── State ────────────────────────────────────────────────────────────────────

const sessions = new Map<number, Session>();
/** create_terminal が id を返すより先に届いた出力の置き場 */
const pendingOutput = new Map<number, Uint8Array[]>();
/** 同上。すぐ終了するコマンドだと、登録より先に終了が届く */
const pendingExit = new Set<number>();
/**
 * 明示的に閉じたタブ。閉じた後にも pty の後始末で出力と終了イベントが届くので、
 * 「まだ登録されていない」と区別して捨てるために持つ。
 * 消さずに残す (id は再利用されないので、閉じたタブ 1 つにつき数値 1 個で済む)。
 */
const closedSessions = new Set<number>();
let ptyEvents: Promise<void> | null = null;

// ── Encoding ─────────────────────────────────────────────────────────────────
//
// pty との受け渡しは base64 で、中身は UTF-8 のバイト列。atob の結果を
// そのまま write / btoa に渡すと「1 バイト = 1 文字」の binary string を
// UTF-16 の文字列として扱うことになり、非 ASCII が壊れる (入力側は
// U+00FF 超で btoa が例外を投げる)。必ずバイト列を経由すること。

function decodeBase64(encoded: string): Uint8Array {
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

/** xterm の onBinary が渡す「1 バイト = 1 文字」の文字列をバイト列に戻す */
function binaryStringToBytes(data: string): Uint8Array {
  const bytes = new Uint8Array(data.length);
  for (let i = 0; i < data.length; i++) {
    bytes[i] = data.charCodeAt(i) & 0xff;
  }
  return bytes;
}

// ── Session ──────────────────────────────────────────────────────────────────

export function loadConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("get_config");
}

/** ターミナルを作れなかった時に、真っ白なウインドウではなく理由を出す */
export function showStartupError(container: HTMLElement, error: unknown): void {
  const box = document.createElement("pre");
  box.className = "startup-error";
  box.textContent = `Failed to start the terminal:\n${String(error)}`;
  container.appendChild(box);
}

/** 実際に描画されるターミナルの背景色 */
function terminalBackground(config: AppConfig): string {
  return config.theme.background ?? DEFAULT_THEME.background ?? "#111111";
}

/**
 * ウインドウ全体をターミナルと同じ色で塗る。fit の端数やスクロールバーの溝が
 * 別の色で浮かないようにするため。
 */
export function applyTerminalBackground(config: AppConfig): void {
  document.documentElement.style.setProperty(
    "--terminal-background",
    terminalBackground(config),
  );
}

export function setupPtyEvents(): Promise<void> {
  if (!ptyEvents) {
    ptyEvents = registerPtyEvents();
  }
  return ptyEvents;
}

async function registerPtyEvents(): Promise<void> {
  // 受信対象をこの webview に限定する。素の listen() は target を Any で登録し、
  // tauri 側は Any のリスナーには emit_to の絞り込みを無視して配送するため、
  // もう一方のウインドウの出力まで届いて pendingOutput に溜まり続ける。
  const self = getCurrentWebviewWindow();

  await self.listen<{ tab_id: number; data: string }>("terminal-output", ({ payload }) => {
    const session = sessions.get(payload.tab_id);
    if (session) {
      // pty の読み出し境界でマルチバイト文字が分断されるので、文字列では
      // なくバイト列で渡す (xterm 内蔵の UTF-8 デコーダが跨いで処理する)。
      const bytes = decodeBase64(payload.data);
      session.context.feed(bytes);
      session.terminal.write(bytes);
      return;
    }
    if (closedSessions.has(payload.tab_id)) {
      return;
    }
    const bytes = decodeBase64(payload.data);
    const queued = pendingOutput.get(payload.tab_id);
    if (queued) {
      queued.push(bytes);
    } else {
      pendingOutput.set(payload.tab_id, [bytes]);
    }
  });

  await self.listen<{ tab_id: number }>("terminal-exit", ({ payload }) => {
    const session = sessions.get(payload.tab_id);
    if (session) {
      handleExit(session);
      return;
    }
    if (closedSessions.has(payload.tab_id)) {
      return;
    }
    pendingExit.add(payload.tab_id);
  });
}

/**
 * @param launch コマンドライン (`astragal -e`) から届いた要求の id。Rust 側が持っている
 *   コマンドと開始位置でシェルを起動する
 */
export async function startSession(
  element: HTMLElement,
  config: AppConfig,
  launch?: number,
): Promise<Session> {
  await setupPtyEvents();

  const terminal = new Terminal({
    cursorBlink: true,
    cursorStyle: "block",
    fontFamily: config.font.family,
    fontSize: config.font.size,
    theme: { ...DEFAULT_THEME, ...config.theme } as ITheme,
    allowTransparency: true,
    smoothScrollDuration: 0,
    // terminal.unicode は proposed API 扱いで、これが無いと getter が throw する
    allowProposedApi: true,
    // Windows の pty は ConPTY。伝えておくと xterm が ConPTY 向けの補正を入れる
    // (行を増やした時にスクロールバックから戻す、リフローを止める等)。buildNumber を
    // 渡さないので、Windows 11 の新しい ConPTY でもリフローは止めたままになる (安全側)。
    ...(IS_WINDOWS ? { windowsPty: { backend: "conpty" as const } } : {}),
  });

  const fitAddon = new FitAddon();
  terminal.loadAddon(fitAddon);
  terminal.loadAddon(createImageAddon());
  const search = createSearchAddon(terminal);
  const links = enableLinks(terminal);

  // xterm's built-in width table is Unicode 6, where emoji are one cell wide. The glyph the font
  // draws is two cells wide, so it gets clipped down the middle and everything after it on the
  // line sits one column off from where the shell thinks it is. Unicode 11 widths fix both.
  // activeVersion only accepts a version that has been registered, so this must follow loadAddon.
  terminal.loadAddon(new Unicode11Addon());
  terminal.unicode.activeVersion = "11";

  terminal.open(element);
  // open() の後でないと xterm がマウスイベントのリスナーを登録していない
  const mouse = attachMouseIntegration(terminal);

  // 失敗したら、ここまでに登録したものを外す。外さないと、表示されない端末がリンクの購読と
  // マウス統合の対象に残り続ける
  const id = await invoke<number>("create_terminal", { launch: launch ?? null }).catch((e: unknown) => {
    links.dispose();
    mouse.dispose();
    terminal.dispose();
    throw e;
  });
  const session: Session = {
    id,
    context: new TerminalContext(),
    terminal,
    fitAddon,
    search,
    links,
    mouse,
    closeOnExit: config.terminal.close_on_exit,
    userInteracted: false,
    exited: false,
  };
  sessions.set(id, session);

  const queued = pendingOutput.get(id);
  if (queued) {
    pendingOutput.delete(id);
    queued.forEach((bytes) => { session.context.feed(bytes); terminal.write(bytes); });
  }
  // 出力を流し切ってから終了を出す (順序が入れ替わらないように)
  if (pendingExit.delete(id)) {
    handleExit(session);
  }

  terminal.onData((data) => { session.context.input(); writeStdin(id, new TextEncoder().encode(data)); });
  terminal.onBinary((data) => writeStdin(id, binaryStringToBytes(data)));

  // 「ユーザーが使ったタブか」を覚える。onData では代用できない。rc ファイルが投げる
  // 端末問い合わせ (\x1b[6n 等) への自動応答でも発火してしまうため。
  terminal.onKey(() => {
    session.userInteracted = true;
  });
  terminal.textarea?.addEventListener("paste", () => {
    session.userInteracted = true;
  });
  terminal.onResize(({ cols, rows }) => {
    invoke("resize_terminal", { tabId: id, rows, cols }).catch(console.error);
  });

  return session;
}

/**
 * シェルが終了した時の分岐。
 *
 * 一度も入力を受けていないタブは、close_on_exit が有効でも閉じない。shell.command /
 * shell.args の設定を誤るとシェルは起動して即終了するが、タブごと消すとシェルが出した
 * エラーも [Process exited] も残らず、空のウインドウだけになって GUI からは設定ミスを
 * 診断できない。判定を経過時間ではなく入力の有無にしているのは、初期化に時間のかかる
 * シェルが失敗した場合も拾うため。exit や Ctrl+D で閉じる動線は入力を伴うので、
 * この条件には掛からない。
 */
function handleExit(session: Session): void {
  // Windows では子の終了待ちと pty の EOF の両方から届きうる (lib.rs の spawn_exit_waiter)
  if (session.exited) {
    return;
  }
  session.exited = true;
  if (!session.closeOnExit || !session.userInteracted) {
    writeExitNotice(session, session.closeOnExit);
    return;
  }
  session.onExit?.();
}

function writeExitNotice(session: Session, keptOpen: boolean): void {
  // 「入力を受けていないから残した」とは書かない。検知しているのは onKey と paste で、
  // IME 変換やマウスレポートは onData にしか流れず、拾えていないため。
  const notice = keptOpen
    ? "[Process exited; keeping this tab open so the output stays readable]"
    : "[Process exited]";
  session.terminal.write(`\r\n\x1b[33m${notice}\x1b[0m\r\n`);
}

/**
 * シェルが終了した時の後始末を登録する。
 *
 * 登録より先に終了が届くことはある (すぐ終わるコマンド) が、その時点ではまだ誰も入力
 * できていないので handleExit はタブを残す枝に入り、ここで拾い直す必要はない。
 * 閉じる条件を入力の有無以外に変えるなら、取りこぼしの回収がここに要る。
 */
export function setSessionExitHandler(session: Session, onExit: () => void): void {
  session.onExit = onExit;
}

export async function closeSession(session: Session): Promise<void> {
  sessions.delete(session.id);
  pendingOutput.delete(session.id);
  pendingExit.delete(session.id);
  closedSessions.add(session.id);
  session.links.dispose();
  session.mouse.dispose();
  session.terminal.dispose();
  await invoke("close_terminal", { tabId: session.id }).catch(console.error);
}

/** 再起動せずに反映する設定 (Rust の DisplayConfig)。Settings で保存すると届く */
export type DisplayConfig = Pick<AppConfig, "font" | "theme" | "panes">;

/**
 * 開いているターミナルにフォントとテーマを当て直す。フォントの大きさはタブごとの拡大縮小
 * (Cmd+= / Cmd+-) も設定の値に戻る。大きさが変わるので、呼んだ側で fit すること。
 */
export function applyAppearance(session: Session, config: AppConfig): void {
  const { options } = session.terminal;
  options.fontFamily = config.font.family;
  options.fontSize = config.font.size;
  options.theme = { ...DEFAULT_THEME, ...config.theme } as ITheme;
}

/** 表示サイズに合わせる。行数・桁数が変われば onResize 経由で pty も追従する */
export function fitSession(session: Session): void {
  session.fitAddon.fit();
}

export function writeConfigWarning(session: Session, config: AppConfig): void {
  if (!config.warning) {
    return;
  }
  session.terminal.write(
    `\x1b[33mastragal: ${config.warning.replace(/\n/g, "\r\n")}\x1b[0m\r\n` +
      `\x1b[90m(${config.config_path})\x1b[0m\r\n`,
  );
}

/**
 * インライン画像 (imgcat の iTerm2 Inline Image Protocol と SIXEL)。
 *
 * 画像は xterm の描画とは別のキャンバスに重ねて描かれるので、レンダラー (既定の DOM) は
 * そのままでよい。addon は画像を RGBA で保持するため、上限はタブ 1 つあたり
 * storageLimit (MB) で、超えた分は古い順に捨てて代わりにプレースホルダーを出す。
 * 既定の 128 MB はタブが増えると効いてくるので下げている。
 *
 * enableSizeReports (既定 ON) は CSI 14 / 16 / 18 t への応答で、ウインドウとセルのピクセル
 * サイズを画像を出す側に返す。imgcat は使わないが、端末に合わせて縮めてから出すツールの
 * ために既定のままにしている。
 */
function createImageAddon(): ImageAddon {
  return new ImageAddon({
    storageLimit: 64,
  });
}

function writeStdin(id: number, bytes: Uint8Array): void {
  invoke("write_stdin", { tabId: id, data: encodeBase64(bytes) }).catch(console.error);
}
