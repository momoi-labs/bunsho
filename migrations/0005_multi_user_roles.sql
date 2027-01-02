CREATE TYPE user_role AS ENUM ('admin', 'member');

ALTER TABLE admin_users ADD COLUMN role user_role NOT NULL DEFAULT 'member';
UPDATE admin_users SET role = 'admin';

-- squawk-ignore require-concurrent-index-deletion
DROP INDEX admin_users_one_operator_idx;
