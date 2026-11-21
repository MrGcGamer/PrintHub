-- Whether the printer runs its full bed levelling before this job (`printer_check` on start).
-- Off for every job uploaded before this.
ALTER TABLE jobs ADD COLUMN level_bed INTEGER NOT NULL DEFAULT 0 CHECK (level_bed IN (0, 1));
