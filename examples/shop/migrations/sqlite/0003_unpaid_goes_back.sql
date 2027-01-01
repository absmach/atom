-- 0003_unpaid_goes_back
-- Generated from the model. Resolve each `-- review:` and remove its marker before applying.

ALTER TABLE "reservation" ADD COLUMN "paid" INTEGER NOT NULL DEFAULT 0;
