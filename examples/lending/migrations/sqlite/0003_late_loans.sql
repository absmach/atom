-- 0003_late_loans
-- Generated from the model. Resolve each `-- review:` and remove its marker before applying.

ALTER TABLE "loan" ADD COLUMN "overdue" INTEGER NOT NULL DEFAULT 0;
