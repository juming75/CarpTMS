-- Add phone column to vehicle_gps_history table
-- Fix: phone numbers can be 11-20 digits, must be VARCHAR not BIGINT
-- This resolves "integer out of range" errors for terminals with long phone numbers

ALTER TABLE vehicle_gps_history
ADD COLUMN IF NOT EXISTS phone VARCHAR(20);

-- Add index for faster lookups by phone number
CREATE INDEX IF NOT EXISTS idx_gps_history_phone ON vehicle_gps_history(phone);

COMMENT ON COLUMN vehicle_gps_history.phone IS 'Terminal phone number (SIM card number), stored as original input without normalization';
