import type { Resource } from "./resource.js";

export type FileUploadBody =
  | BodyInit
  | Uint8Array
  | (() => BodyInit | Uint8Array | Promise<BodyInit | Uint8Array>);

export interface FileInfo {
  sizeBytes: number;
  contentType: string;
  sha256: string;
  public: boolean;
  url: string;
  updatedAt: string;
}

export interface FileRecord {
  id: string;
  tenantId: string | null;
  ownerId: string | null;
  name: string | null;
  alias: string | null;
  sizeBytes: number;
  contentType: string;
  sha256: string;
  public: boolean;
  url: string;
  createdAt: string;
  updatedAt: string;
}

export interface UploadFileOptions {
  tenantId?: string | null | undefined;
  name?: string | undefined;
  alias?: string | undefined;
  ownerId?: string | undefined;
  public?: boolean | undefined;
  contentType?: string | undefined;
  signal?: AbortSignal | undefined;
}

export interface ReplaceFileOptions {
  contentType?: string | undefined;
  signal?: AbortSignal | undefined;
}

export interface DownloadFileOptions {
  range?: string | undefined;
  ifNoneMatch?: string | undefined;
  expires?: number | undefined;
  signature?: string | undefined;
  signal?: AbortSignal | undefined;
}

export interface FileDownloadResult {
  status: number;
  notModified: boolean;
  response: Response;
  etag: string | null;
  contentType: string | null;
  contentRange: string | null;
  contentLength: number | null;
  arrayBuffer(): Promise<ArrayBuffer>;
  bytes(): Promise<Uint8Array>;
  stream: ReadableStream<Uint8Array> | null;
}

export interface SignedUrlResponse {
  url: string;
  expiresAt: string;
}

export interface ResourceWithFile<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> extends Resource<TAttrs> {
  file: FileInfo | null;
}
