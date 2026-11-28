export interface SourceSpan {
  start: number;
  end: number;
}

export interface Diagnostic {
  message: string;
  span: SourceSpan;
}

export interface ParseStatement {
  kind: string;
  name?: string;
  span: SourceSpan;
}

export interface ParseResult {
  ok: boolean;
  diagnostics: Diagnostic[];
  statements: ParseStatement[];
}

export interface Declaration {
  name: string;
  span: SourceSpan;
  fullSpan: SourceSpan;
  kind: string;
  lspKind: number;
  completionKind: number;
  detail: string;
  scope: SourceSpan;
  lexical: boolean;
  member: boolean;
  container: string | null;
  containerSpan: SourceSpan | null;
  typeName: string | null;
}

export interface OutlineSymbol {
  name: string;
  detail: string;
  lspKind: number;
  span: SourceSpan;
  selectionSpan: SourceSpan;
  children: OutlineSymbol[];
}

export interface Word {
  text: string;
  span: SourceSpan;
  member: boolean;
  receiver: string | null;
}

export interface AnalyzeResult {
  ok: boolean;
  diagnostics: Diagnostic[];
  declarations: Declaration[];
  outline: OutlineSymbol[];
  words: Word[];
}

export type NativeBackend = "native" | "wasi";

export declare function parse(source: string): ParseResult;
export declare function analyze(source: string): AnalyzeResult;
export declare function version(): string;
export declare function getBackend(): NativeBackend;

export declare const backend: NativeBackend;
