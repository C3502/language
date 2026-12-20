export interface SourceSpan {
  start: number;
  end: number;
}

export interface Diagnostic {
  message: string;
  span: SourceSpan;
  code: string;
  phase: "parse" | "validate" | "expand" | "project" | "resolve";
}

export interface ProjectDiagnostic extends Diagnostic {
  path: string;
}

export interface ProjectSource {
  path: string;
  source: string;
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
  access?: "public" | "protected" | "private";
  isStatic?: boolean;
  container: string | null;
  containerSpan: SourceSpan | null;
  typeName: string | null;
  importSource: string | null;
  importedName: string | null;
  importKind: "default" | "named" | "namespace" | null;
  quoteScope?: SourceSpan | null;
}

export interface ExportBinding {
  name: string;
  span: SourceSpan;
  declarationIndex: number | null;
  moduleSource: string | null;
  importedName: string | null;
  isTypeOnly: boolean;
}

export interface NamespaceMember {
  namespace: string;
  name: string;
  declarationIndex: number;
  exported: boolean;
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
  quoteScope?: SourceSpan | null;
}

export interface SemanticToken {
  span: SourceSpan;
  tokenType: string;
}

export interface FoldingRange {
  span: SourceSpan;
}

export interface ModuleReference {
  span: SourceSpan;
  source: string;
  isTypeOnly: boolean;
  isDynamic: boolean;
}

export interface QuoteScope {
  span: SourceSpan;
  interpolations: SourceSpan[];
}

export interface AnalyzeResult {
  ok: boolean;
  recovered: boolean;
  diagnostics: Diagnostic[];
  declarations: Declaration[];
  exports: ExportBinding[];
  namespaceMembers: NamespaceMember[];
  outline: OutlineSymbol[];
  foldingRanges: FoldingRange[];
  moduleReferences: ModuleReference[];
  quoteScopes?: QuoteScope[];
  words: Word[];
  operators?: { span: SourceSpan; protocol: string }[];
  memberReceivers?: { span: SourceSpan; expression: SourceSpan; type: string | null; isPath?: boolean }[];
  arrowReturns?: { offset: number; type: string }[];
  macroReturns?: { offset: number; type: string }[];
  moduleDocComment: string | null;
  unusedImports: { name: string; span: SourceSpan }[];
  inactiveTargetSpans: { span: SourceSpan; reason: string }[];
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
export declare function analyze(
  source: string,
  platform?: string | null,
  architecture?: string | null,
  evaluation?: string | null,
  sourcePath?: string | null,
): AnalyzeResult;
export declare function semanticTokens(
  source: string,
  platform?: string | null,
  architecture?: string | null,
  evaluation?: string | null,
  sourcePath?: string | null,
): SemanticToken[];
export interface IndexedExport {
  label: string;
  detail: string;
  kind: number;
  typeOnly: boolean;
  hasType: boolean;
  isAnnotation: boolean;
  isDefault: boolean;
}
export declare function indexExports(
  source: string,
  platform?: string | null,
  architecture?: string | null,
  evaluation?: string | null,
  sourcePath?: string | null,
): IndexedExport[] | null;
export declare function semanticTokenTypes(): string[];
export declare function checkProject(
  sourcesJson: string,
  platform?: string | null,
  architecture?: string | null,
  evaluation?: string | null,
): ProjectDiagnostic[];
export declare function checkEditorProject(
  sourcesJson: string,
  readSource: (path: string) => string | undefined,
  platform?: string | null,
  architecture?: string | null,
  evaluation?: string | null,
): ProjectDiagnostic[];
export declare function analyzeEditorProject(
  sourcesJson: string,
  readSource: (path: string) => string | undefined,
  platform?: string | null,
  architecture?: string | null,
  evaluation?: string | null,
): { diagnostics: ProjectDiagnostic[]; analyses: { path: string; analysis: AnalyzeResult }[] };
export declare function signatureHelp(
  source: string,
  utf16Offset: number,
  sourcePath?: string | null,
): SignatureHelp | null;
export declare function version(): string;
export declare function getBackend(): NativeBackend;

export declare const backend: NativeBackend;
