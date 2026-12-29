-- 0001_init
-- Generated from the model. Resolve each `-- review:` and remove its marker before applying.

DROP VIEW IF EXISTS "principal_info";

CREATE TABLE "principals" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
  "kind" TEXT NOT NULL CHECK ("kind" IN ('agent', 'application', 'device', 'human', 'service', 'workload')),
  UNIQUE (id, "kind")
);

CREATE TABLE "tenants" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "updated_at" TEXT,
  "name" TEXT NOT NULL CHECK (length("name") BETWEEN 1 AND 120),
  "time_zone" TEXT CHECK (length("time_zone") BETWEEN 1 AND 64),
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'frozen', 'deleted')),
  "managed_by" TEXT,
  "deleted_at" TEXT
);
CREATE UNIQUE INDEX "tenants_name_live" ON "tenants" ("name") WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "tenants_alias_live" ON "tenants" ("alias") WHERE "deleted_at" IS NULL;

CREATE TABLE "platform" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6))))
);

CREATE TABLE "human" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'human' CHECK ("kind" = 'human'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
CREATE UNIQUE INDEX "human_name_live" ON "human" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "human_alias_live" ON "human" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "human_external_id_live" ON "human" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;

CREATE TABLE "device" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'device' CHECK ("kind" = 'device'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
CREATE UNIQUE INDEX "device_name_live" ON "device" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "device_alias_live" ON "device" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "device_external_id_live" ON "device" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;

CREATE TABLE "service_account" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'service' CHECK ("kind" = 'service'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
CREATE UNIQUE INDEX "service_account_name_live" ON "service_account" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "service_account_alias_live" ON "service_account" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "service_account_external_id_live" ON "service_account" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;

CREATE TABLE "workload" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'workload' CHECK ("kind" = 'workload'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
CREATE UNIQUE INDEX "workload_name_live" ON "workload" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "workload_alias_live" ON "workload" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "workload_external_id_live" ON "workload" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;

CREATE TABLE "application" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'application' CHECK ("kind" = 'application'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
CREATE UNIQUE INDEX "application_name_live" ON "application" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "application_alias_live" ON "application" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "application_external_id_live" ON "application" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;

CREATE TABLE "agent" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'agent' CHECK ("kind" = 'agent'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
CREATE UNIQUE INDEX "agent_name_live" ON "agent" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "agent_alias_live" ON "agent" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "agent_external_id_live" ON "agent" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;

CREATE TABLE "tenant_memberships" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "tenant_id" BLOB NOT NULL,
  "principal_kind" TEXT NOT NULL CHECK ("principal_kind" IN ('agent', 'application', 'device', 'human', 'service', 'workload')),
  "principal_id" BLOB NOT NULL,
  "roles" TEXT NOT NULL DEFAULT '[]' CHECK (json_valid("roles")),
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'invited', 'suspended', 'left')),
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  FOREIGN KEY ("principal_id", "principal_kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  UNIQUE ("tenant_id", "principal_id"),
  UNIQUE ("tenant_id", id)
);
CREATE INDEX "tenant_memberships_principal_id_ix" ON "tenant_memberships" ("principal_id");

CREATE TABLE "note" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
  "author_id" BLOB NOT NULL,
  "shared" INTEGER NOT NULL DEFAULT 0,
  "team_id" BLOB NOT NULL,
  "text" TEXT CHECK (length("text") BETWEEN 0 AND 5000),
  "title" TEXT NOT NULL CHECK (length("title") BETWEEN 1 AND 200),
  FOREIGN KEY ("author_id") REFERENCES "human" (id),
  FOREIGN KEY ("team_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("team_id", id)
);
CREATE INDEX "note_team_id_author_id_ix" ON "note" ("team_id", "author_id");

CREATE VIEW "principal_info" AS
SELECT t.id, t."kind", t."name", t."status", t."managed_by", t."alias", t."external_id", t."tenant_id" AS tenant_id, t."created_at", t."deleted_at" FROM "human" t
UNION ALL
SELECT t.id, t."kind", t."name", t."status", t."managed_by", t."alias", t."external_id", t."tenant_id" AS tenant_id, t."created_at", t."deleted_at" FROM "device" t
UNION ALL
SELECT t.id, t."kind", t."name", t."status", t."managed_by", t."alias", t."external_id", t."tenant_id" AS tenant_id, t."created_at", t."deleted_at" FROM "service_account" t
UNION ALL
SELECT t.id, t."kind", t."name", t."status", t."managed_by", t."alias", t."external_id", t."tenant_id" AS tenant_id, t."created_at", t."deleted_at" FROM "workload" t
UNION ALL
SELECT t.id, t."kind", t."name", t."status", t."managed_by", t."alias", t."external_id", t."tenant_id" AS tenant_id, t."created_at", t."deleted_at" FROM "application" t
UNION ALL
SELECT t.id, t."kind", t."name", t."status", t."managed_by", t."alias", t."external_id", t."tenant_id" AS tenant_id, t."created_at", t."deleted_at" FROM "agent" t;
