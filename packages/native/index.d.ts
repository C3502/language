export interface SourceSpan {
  start: number;
  end: number;
}

export interface Diagnostic {
  message: string;
  span: SourceSpan;
  code: string;
  phase: "parse" | "validate" | "resolve";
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
  importSource: string | null;
  importedName: string | null;
  importKind: "default" | "named" | "namespace" | null;
}

export interface ExportBinding {
  name: string;
  span: SourceSpan;
  declarationIndex: number | null;
  moduleSource: string | null;
  importedName: string | null;
  isTypeOnly: boolean;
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

export interface FoldingRange {
  span: SourceSpan;
}

export interface ModuleReference {
  span: SourceSpan;
  source: string;
  isTypeOnly: boolean;
}

export interface AnalyzeResult {
  ok: boolean;
  diagnostics: Diagnostic[];
  declarations: Declaration[];
  exports: ExportBinding[];
  outline: OutlineSymbol[];
  foldingRanges: FoldingRange[];
  moduleReferences: ModuleReference[];
  words: Word[];
}

export interface SignatureParameter {
  label: string;
  optional: boolean;
  isRest: boolean;
}

export interface Signature {
  label: string;
  parameters: SignatureParameter[];
  returnType: string | null;
  isConstructor: boolean;
}

export interface SignatureHelp {
  signatures: Signature[];
  activeSignature: number;
  activeParameter: number;
}

export type NativeBackend = "native" | "wasi";

export declare function parse(source: string): ParseResult;
export declare function analyze(source: string): AnalyzeResult;
export declare function signatureHelp(
  source: string,
  utf16Offset: number,
): SignatureHelp | null;
export declare function version(): string;
export declare function getBackend(): NativeBackend;

export declare const backend: NativeBackend;
