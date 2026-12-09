import { RESOURCE_FIELDS } from "./collections.js";
import { AtomError } from "./errors.js";
import type { Transport } from "./transport.js";
import type {
  DownloadFileOptions,
  FileDownloadResult,
  FileRecord,
  FileUploadBody,
  ReplaceFileOptions,
  ResourceWithFile,
  SignedUrlResponse,
  UploadFileOptions,
} from "./types/files.js";

interface RawFileResponse {
  id: string;
  tenant_id: string | null;
  owner_id: string | null;
  name: string | null;
  alias: string | null;
  size_bytes: number;
  content_type: string;
  sha256: string;
  public: boolean;
  url: string;
  created_at: string;
  updated_at: string;
}

interface RawSignedUrlResponse {
  url: string;
  expires_at: string;
}

const GET_FILE_METADATA_QUERY = `
  query GetFileMetadata($id: ID!) {
    resource(id: $id) {
      ${RESOURCE_FIELDS}
      file {
        sizeBytes
        contentType
        sha256
        public
        url
        updatedAt
      }
    }
  }
`;

function normalizeFileResponse(raw: RawFileResponse): FileRecord {
  return {
    id: raw.id,
    tenantId: raw.tenant_id,
    ownerId: raw.owner_id,
    name: raw.name,
    alias: raw.alias,
    sizeBytes: raw.size_bytes,
    contentType: raw.content_type,
    sha256: raw.sha256,
    public: raw.public,
    url: raw.url,
    createdAt: raw.created_at,
    updatedAt: raw.updated_at,
  };
}

function resolveContentType(
  body: FileUploadBody,
  explicitContentType?: string,
): string {
  if (explicitContentType) {
    return explicitContentType;
  }
  if (
    typeof body !== "function" &&
    typeof Blob !== "undefined" &&
    body instanceof Blob &&
    body.type
  ) {
    return body.type;
  }
  return "application/octet-stream";
}

export class FilesClient {
  private readonly transport: Transport;

  constructor(transport: Transport) {
    this.transport = transport;
  }

  async upload(
    body: FileUploadBody,
    options: UploadFileOptions = {},
  ): Promise<FileRecord> {
    const tenantId =
      options.tenantId !== undefined
        ? options.tenantId
        : this.transport.getActiveTenantId();

    const raw = await this.transport.requestRestJson<RawFileResponse>(
      "/files",
      {
        method: "POST",
        query: {
          tenant_id: tenantId,
          name: options.name,
          alias: options.alias,
          owner_id: options.ownerId,
          public: options.public,
        },
        headers: {
          "Content-Type": resolveContentType(body, options.contentType),
        },
        ...(typeof body === "function" ? { bodyFactory: body } : { body }),
        signal: options.signal,
      },
    );
    return normalizeFileResponse(raw);
  }

  async replace(
    id: string,
    body: FileUploadBody,
    options: ReplaceFileOptions = {},
  ): Promise<FileRecord> {
    const raw = await this.transport.requestRestJson<RawFileResponse>(
      `/files/${encodeURIComponent(id)}`,
      {
        method: "PUT",
        headers: {
          "Content-Type": resolveContentType(body, options.contentType),
        },
        ...(typeof body === "function" ? { bodyFactory: body } : { body }),
        signal: options.signal,
      },
    );
    return normalizeFileResponse(raw);
  }

  async delete(id: string, signal?: AbortSignal): Promise<void> {
    await this.transport.requestRestResponse(
      `/files/${encodeURIComponent(id)}`,
      {
        method: "DELETE",
        signal,
      },
    );
  }

  async getMetadata<
    TAttrs extends Record<string, unknown> = Record<string, unknown>,
  >(id: string): Promise<ResourceWithFile<TAttrs>> {
    const data = await this.transport.graphql<{
      resource: ResourceWithFile<TAttrs>;
    }>({
      query: GET_FILE_METADATA_QUERY,
      variables: { id },
    });
    return data.resource;
  }

  async download(
    id: string,
    options: DownloadFileOptions = {},
  ): Promise<FileDownloadResult> {
    const headers: Record<string, string> = {};
    if (options.range !== undefined) {
      headers.Range = options.range;
    }
    if (options.ifNoneMatch !== undefined) {
      headers["If-None-Match"] = options.ifNoneMatch;
    }

    const isSigned =
      options.expires !== undefined && options.signature !== undefined;

    const response = await this.transport.requestRestResponse(
      `/files/${encodeURIComponent(id)}`,
      {
        method: "GET",
        query: {
          expires: options.expires,
          signature: options.signature,
        },
        headers,
        skipAuth: isSigned,
        signal: options.signal,
      },
    );

    const rawContentLength = response.headers.get("content-length");
    const parsedLength =
      rawContentLength !== null ? Number.parseInt(rawContentLength, 10) : null;

    return {
      status: response.status,
      notModified: response.status === 304,
      response,
      etag: response.headers.get("etag"),
      contentType: response.headers.get("content-type"),
      contentRange: response.headers.get("content-range"),
      contentLength:
        parsedLength !== null && Number.isFinite(parsedLength)
          ? parsedLength
          : null,
      arrayBuffer: () => response.arrayBuffer(),
      bytes: async () => new Uint8Array(await response.arrayBuffer()),
      stream: response.body,
    };
  }

  async createSignedUrl(
    id: string,
    expiresInSeconds: number,
  ): Promise<SignedUrlResponse> {
    if (!Number.isInteger(expiresInSeconds) || expiresInSeconds < 1) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: "expiresInSeconds must be a positive integer",
      });
    }
    const raw = await this.transport.requestRestJson<RawSignedUrlResponse>(
      `/files/${encodeURIComponent(id)}/signed-url`,
      {
        method: "POST",
        json: { expires_in: expiresInSeconds },
      },
    );
    return {
      url: raw.url,
      expiresAt: raw.expires_at,
    };
  }
}
