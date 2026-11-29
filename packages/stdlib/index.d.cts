export interface StdlibFile {
  readonly specifier: string
  readonly file: string
  readonly source: string
}

export declare const STDLIB_FILES: ReadonlyArray<Readonly<Omit<StdlibFile, "source">>>

export declare function version(): string

export declare function resolveStdlibSpecifier(specifier: string): string | null

export declare function resolveStdlibPath(specifier: string): string | null

export declare function getStdlibFiles(): StdlibFile[]
