-- A scan can be typed: staff key in the number printed on the shirt when
-- neither the chip nor the QR code can be read. It is kept apart from 'nfc'
-- and 'qr' because a typed number proves less than a shirt in hand, so the
-- audit must be able to tell them apart.
--
-- On its own because a new enum value cannot be used in the transaction
-- that adds it; 0005 puts it to use.
ALTER TYPE point_source ADD VALUE 'typed' AFTER 'qr';
