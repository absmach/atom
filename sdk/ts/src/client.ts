import { AuthClient } from "./auth.js";
import { BatchClient } from "./batch.js";
import {
  CollectionClient,
  type CollectionDefaults,
  ResourcesClient,
} from "./collections.js";
import type { AtomClientOptions } from "./config.js";
import type { GraphqlRawResult } from "./errors.js";
import { FilesClient } from "./files.js";
import { type GraphqlRequestOptions, Transport } from "./transport.js";

export class AtomClient {
  readonly transport: Transport;
  readonly auth: AuthClient;
  readonly resources: ResourcesClient;
  readonly batch: BatchClient;
  readonly files: FilesClient;

  constructor(options: AtomClientOptions) {
    this.transport = new Transport(options);
    this.auth = new AuthClient(this.transport);
    this.resources = new ResourcesClient(this.transport);
    this.batch = new BatchClient(this.transport);
    this.files = new FilesClient(this.transport);
  }

  collection<TAttrs extends Record<string, unknown> = Record<string, unknown>>(
    kind: string,
    defaults: CollectionDefaults = {},
  ): CollectionClient<TAttrs> {
    return new CollectionClient<TAttrs>(kind, this.transport, defaults);
  }

  graphql<TData>(request: GraphqlRequestOptions): Promise<TData> {
    return this.transport.graphql<TData>(request);
  }

  graphqlRaw<TData>(
    request: GraphqlRequestOptions,
  ): Promise<GraphqlRawResult<TData>> {
    return this.transport.graphqlRaw<TData>(request);
  }
}
