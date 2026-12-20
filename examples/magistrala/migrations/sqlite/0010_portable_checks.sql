-- Replace REGEXP constraints with portable SQLite checks.
PRAGMA foreign_keys = OFF;
PRAGMA legacy_alter_table = ON;

CREATE TABLE "tenants__proton_new" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "updated_at" TEXT,
  "name" TEXT NOT NULL,
  "time_zone" TEXT CHECK (length("time_zone") BETWEEN 1 AND 64),
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'frozen', 'deleted')),
  "managed_by" TEXT,
  "deleted_at" TEXT
);
INSERT INTO "tenants__proton_new" ("id", "created_at", "updated_at", "name", "time_zone", "alias", "status", "managed_by", "deleted_at") SELECT "id", "created_at", "updated_at", "name", "time_zone", "alias", "status", "managed_by", "deleted_at" FROM "tenants";
DROP TABLE "tenants";
ALTER TABLE "tenants__proton_new" RENAME TO "tenants";
CREATE UNIQUE INDEX "tenants_name_live" ON "tenants" ("name") WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "tenants_alias_live" ON "tenants" ("alias") WHERE "deleted_at" IS NULL;

CREATE TABLE "human__proton_new" (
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
INSERT INTO "human__proton_new" ("id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at") SELECT "id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at" FROM "human";
DROP TABLE "human";
ALTER TABLE "human__proton_new" RENAME TO "human";
CREATE UNIQUE INDEX "human_name_live" ON "human" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "human_alias_live" ON "human" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "human_external_id_live" ON "human" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE INDEX "human_tenant_id_list" ON "human" ("tenant_id", id);

CREATE TABLE "service_account__proton_new" (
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
INSERT INTO "service_account__proton_new" ("id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at") SELECT "id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at" FROM "service_account";
DROP TABLE "service_account";
ALTER TABLE "service_account__proton_new" RENAME TO "service_account";
CREATE UNIQUE INDEX "service_account_name_live" ON "service_account" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "service_account_alias_live" ON "service_account" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "service_account_external_id_live" ON "service_account" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE INDEX "service_account_tenant_id_list" ON "service_account" ("tenant_id", id);

CREATE TABLE "workload__proton_new" (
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
INSERT INTO "workload__proton_new" ("id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at") SELECT "id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at" FROM "workload";
DROP TABLE "workload";
ALTER TABLE "workload__proton_new" RENAME TO "workload";
CREATE UNIQUE INDEX "workload_name_live" ON "workload" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "workload_alias_live" ON "workload" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "workload_external_id_live" ON "workload" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE INDEX "workload_tenant_id_list" ON "workload" ("tenant_id", id);

CREATE TABLE "application__proton_new" (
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
INSERT INTO "application__proton_new" ("id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at") SELECT "id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at" FROM "application";
DROP TABLE "application";
ALTER TABLE "application__proton_new" RENAME TO "application";
CREATE UNIQUE INDEX "application_name_live" ON "application" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "application_alias_live" ON "application" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "application_external_id_live" ON "application" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE INDEX "application_tenant_id_list" ON "application" ("tenant_id", id);

CREATE TABLE "agent__proton_new" (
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
INSERT INTO "agent__proton_new" ("id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at") SELECT "id", "kind", "created_at", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at" FROM "agent";
DROP TABLE "agent";
ALTER TABLE "agent__proton_new" RENAME TO "agent";
CREATE UNIQUE INDEX "agent_name_live" ON "agent" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "agent_alias_live" ON "agent" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "agent_external_id_live" ON "agent" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE INDEX "agent_tenant_id_list" ON "agent" ("tenant_id", id);

CREATE TABLE "device__proton_new" (
  id BLOB PRIMARY KEY,
  "kind" TEXT NOT NULL DEFAULT 'device' CHECK ("kind" = 'device'),
  "created_at" TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
  "group_id" BLOB,
  "name" TEXT NOT NULL,
  "status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended')),
  "managed_by" TEXT,
  "alias" TEXT CHECK (length("alias") BETWEEN 1 AND 63 AND "alias" NOT GLOB '*[^a-z0-9-]*' AND "alias" GLOB '[a-z0-9]*' AND "alias" GLOB '*[a-z0-9]') CHECK (NOT ((length("alias") = 32 AND "alias" NOT GLOB '*[^0-9a-f]*') OR ("alias" GLOB '????????-????-????-????-????????????' AND length(replace("alias", '-', '')) = 32 AND replace("alias", '-', '') NOT GLOB '*[^0-9a-f]*'))),
  "external_id" TEXT CHECK (length("external_id") BETWEEN 1 AND 255) CHECK ("external_id" <> '' AND "external_id" NOT GLOB '[' || char(32, 9, 10, 11, 12, 13) || ']*' AND "external_id" NOT GLOB '*[' || char(32, 9, 10, 11, 12, 13) || ']'),
  "revision" INTEGER NOT NULL DEFAULT 1,
  "tenant_id" BLOB,
  "deleted_at" TEXT,
  FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE,
  FOREIGN KEY ("tenant_id", "group_id") REFERENCES "group" ("workspace_id", id),
  FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("tenant_id", id)
);
INSERT INTO "device__proton_new" ("id", "kind", "created_at", "group_id", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at") SELECT "id", "kind", "created_at", "group_id", "name", "status", "managed_by", "alias", "external_id", "revision", "tenant_id", "deleted_at" FROM "device";
DROP TABLE "device";
ALTER TABLE "device__proton_new" RENAME TO "device";
CREATE UNIQUE INDEX "device_name_live" ON "device" ("name", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "device_alias_live" ON "device" ("alias", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE UNIQUE INDEX "device_external_id_live" ON "device" ("external_id", COALESCE("tenant_id", x'00000000000000000000000000000000')) WHERE "deleted_at" IS NULL;
CREATE INDEX "device_group_id_parent" ON "device" ("group_id");
CREATE INDEX "device_tenant_id_list" ON "device" ("tenant_id", id);

CREATE TABLE "channel__proton_new" (
  id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
  "group_id" BLOB,
  "name" TEXT NOT NULL CHECK (length("name") BETWEEN 1 AND 256),
  "route" TEXT,
  "workspace_id" BLOB NOT NULL,
  FOREIGN KEY ("workspace_id", "group_id") REFERENCES "group" ("workspace_id", id),
  FOREIGN KEY ("workspace_id") REFERENCES "tenants" (id) ON DELETE CASCADE,
  UNIQUE ("workspace_id", id)
);
INSERT INTO "channel__proton_new" ("id", "group_id", "name", "route", "workspace_id") SELECT "id", "group_id", "name", "route", "workspace_id" FROM "channel";
DROP TABLE "channel";
ALTER TABLE "channel__proton_new" RENAME TO "channel";
CREATE INDEX "channel_workspace_id_group_id_ix" ON "channel" ("workspace_id", "group_id");
CREATE INDEX "channel_workspace_id_route_ix" ON "channel" ("workspace_id", "route");
CREATE INDEX "channel_group_id_parent" ON "channel" ("group_id");

PRAGMA legacy_alter_table = OFF;
PRAGMA foreign_keys = ON;
