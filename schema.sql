CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY,
    email TEXT UNIQUE,
    password TEXT NOT NULL,
    email_verified INTEGER DEFAULT 0
);

CREATE TABLE IF NOT EXISTS profiles (
    id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    full_name TEXT, phone TEXT, role TEXT, languages TEXT,
    official_name TEXT, aadhar_number TEXT, education_level TEXT,
    certification_proof TEXT, dob TEXT, emergency_phone TEXT,
    verification_status TEXT DEFAULT 'unverified',
    occupation TEXT, location TEXT, aadhar_image_proof TEXT,
    urgent_calls TEXT, first_time TEXT,
    disability_type TEXT, disability_certificate TEXT,
    availability_slots TEXT,
    is_sos_registered INTEGER DEFAULT 1,
    sos_dispatch_count INTEGER DEFAULT 0,
    last_sos_dispatched_at TEXT,
    sos_status TEXT DEFAULT 'available',
    avatar_url TEXT
);

CREATE TABLE IF NOT EXISTS scribe_achievements (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scribe_id TEXT NOT NULL,
    badge_key TEXT NOT NULL,
    badge_title TEXT NOT NULL,
    badge_icon TEXT NOT NULL,
    unlocked_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS certificates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scribe_id TEXT NOT NULL,
    certificate_hash TEXT UNIQUE NOT NULL,
    title TEXT NOT NULL,
    issued_at TEXT NOT NULL,
    total_jobs INTEGER DEFAULT 0,
    total_hours INTEGER DEFAULT 0
);

CREATE TABLE IF NOT EXISTS exam_requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    student_id TEXT NOT NULL, student_name TEXT, dob TEXT,
    education_grade TEXT, phone TEXT, emergency_phone TEXT,
    exam_type TEXT, exam_language TEXT, id_proof TEXT,
    status TEXT DEFAULT 'pending', scribe_id TEXT,
    created_at TEXT, subject TEXT, exam_date TEXT,
    exam_venue TEXT, admit_card_proof TEXT,
    is_prebooking TEXT DEFAULT 'no',
    is_emergency TEXT DEFAULT 'no',
    google_maps_url TEXT,
    private_scribe_id TEXT,
    exam_duration REAL DEFAULT 3
);

CREATE TABLE IF NOT EXISTS scribe_applications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id INTEGER NOT NULL, scribe_id TEXT NOT NULL,
    scribe_name TEXT, status TEXT DEFAULT 'pending', created_at TEXT,
    type TEXT DEFAULT 'exam'
);

CREATE TABLE IF NOT EXISTS notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id TEXT NOT NULL, title TEXT NOT NULL,
    message TEXT NOT NULL, is_read INTEGER DEFAULT 0, created_at TEXT
);

CREATE TABLE IF NOT EXISTS chat_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id INTEGER NOT NULL, sender_id TEXT NOT NULL,
    message TEXT NOT NULL, created_at TEXT,
    message_type TEXT DEFAULT 'text',
    media_url TEXT,
    media_duration INTEGER DEFAULT 0,
    file_key TEXT, mime_type TEXT, size_bytes INTEGER
);

CREATE TABLE IF NOT EXISTS support_tickets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id TEXT NOT NULL,
    email TEXT NOT NULL,
    phone TEXT NOT NULL,
    issue_type TEXT NOT NULL,
    description TEXT NOT NULL,
    reference_image TEXT,
    status TEXT DEFAULT 'pending',
    created_at TEXT
);

CREATE TABLE IF NOT EXISTS scribe_reviews (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id INTEGER UNIQUE NOT NULL,
    student_id TEXT NOT NULL,
    scribe_id TEXT NOT NULL,
    rating_punctuality INTEGER,
    rating_communication INTEGER,
    rating_speed INTEGER,
    rating_behavior INTEGER,
    rating_overall INTEGER,
    remark TEXT,
    created_at TEXT
);
CREATE TABLE IF NOT EXISTS student_reviews (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id INTEGER UNIQUE NOT NULL,
    student_id TEXT NOT NULL,
    scribe_id TEXT NOT NULL,
    rating_overall INTEGER NOT NULL,
    remark TEXT,
    created_at TEXT
);

CREATE TABLE IF NOT EXISTS assignment_requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    student_id TEXT NOT NULL,
    student_name TEXT,
    subject TEXT,
    assignment_title TEXT,
    description TEXT,
    deadline TEXT,
    academic_level TEXT,
    page_count TEXT DEFAULT '1',
    status TEXT DEFAULT 'pending',
    scribe_id TEXT,
    attachments TEXT,
    created_at TEXT
);

