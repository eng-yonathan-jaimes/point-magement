# Project brief: Event points-tracking system

You are a senior full-stack engineer and solution architect. I'm building a system to track points for participants during a multi-day church event. Your first task is to produce an **implementation plan**, not code. I will send follow-up prompts for each part of the build.

Before writing the plan, list any questions where my requirements are ambiguous or contradictory. Where you must assume something to proceed, state the assumption explicitly.

The database schema is already designed and attached as `schema.sql` (PostgreSQL), with an ER diagram in `er_diagram.mermaid`. Treat it as the starting point: build on it, and if you believe something in it should change, explain why before changing it.

## Glossary
- **Participant**: a person who earns points. Each has a unique `participant_number` (1, 2, 3, …) used to calculate teams, and a unique `code` stored on the NFC chip in their shirt and in their QR code.
- **Staff**: helpers who record points, mostly by scanning with Android phones.
- **Admin**: full control of the system.
- **Stage**: a phase of the event with one grouping rule. A stage contains several contests.
- **Contest**: a competition inside a stage (e.g., running, tug-of-war), with its own team placement points.
- **Activity**: a time window (start and end) in which a contest's points are recorded, with a scoring mode.
- **Team**: a set of participants that receives points together. Teams are generated from the stage's rule, and membership is **calculated** from the participant number, never stored.

## 1. Participant registration
- Import participants from CSV or Excel (.xlsx).
- Add and edit participants manually through a form (first name, last name, age, church, number, code) from the web app, a desktop browser, or the phone app.
- Admins can grant staff the permission to register participants.

## 2. Stages, teams, contests, and activities
**Grouping modes** (set on the stage):
- *Individual*: points go to the scanned participant only.
- *Blocks*: teams of N consecutive numbers (1–20, 21–40, …). Team count = ceil(participants / N), so 100 participants in blocks of 20 gives 5 teams and 200 gives 10.
- *Last digit*: teams by the number's last digit (ends in 0 … ends in 9), always 10 teams.
- *Even/odd*: 2 teams.

Team membership changes between stages. Example: participant #2 is on team "1–20" in stage 1, team "ends in 2" in stage 2, and team "even" in stage 3. The number of people per team is calculated from turnout, never stored.

**Activity scoring modes**:
- *Ranked scan*: points depend on scan order within the activity, using an admin-defined ladder (1st scan = 10, 2nd = 9, … 10th = 1), with a default value (e.g., 1) for everyone after the ladder.
- *Fixed scan*: every scan earns the same points.
- *Manual*: points are entered by hand (used for team results).

Every scan is attributed automatically to the activity whose time window contains it, based on the scan time. Staff never choose the activity.

**Team results**: each contest has a placement ladder (1st = 50, 2nd = 40, 3rd = 30, … as many positions as needed). When recording a result, staff pick the team and its finishing position. Tied teams share a position and receive the same points. An admin can also enter a custom point value. Points awarded to a team are credited to every member individually.

## 3. Scanning (Android app, staff)
- **Android only** for this version.
- Staff log in with username and password, and must also enter an **access code** each time the app opens, so participants can't misuse a staff phone.
- Once unlocked, the app is immediately ready to read, with no button presses between scans (NFC foreground dispatch or reader mode).
- Primary method: **NFC** chip in the shirt. Fallback: **QR code** via the camera, last enter by **hand**. Staff can switch between them.
- Chip contents (participant code, name, possibly other data) must be **encrypted**. Propose a scheme and a chip type.
- Optional backup: on individual scans, write the participant's new total back to the chip.
- **Duplicate prevention**: one scan per participant per activity. A second scan shows a clear "already scored" message.
- After each scan, show: participant name, previous total, points just awarded, new total.
- The app must recover from errors on its own (lost connection, stuck reader, etc.) without staff intervention.

## 4. Manual point entry
- Admins, and staff with permission, can award team results or add/remove points for any individual, with a reason, from phone or computer.

## 5. Views
- **Public leaderboard (web, mobile-friendly)**: rank, name, total points, points won, points lost.
- **Staff scan screen**: as in §3.
- **Admin panel** (web, desktop, and phone): participants, churches, stages, contests, activities and their ladders, staff accounts and permissions, manual adjustments, and the audit history.

## 6. Roles and permissions
- **Admin**: everything.
- **Staff**: scanning by default. Other permissions (register participants, manual points, manage schedule) are granted individually by the admin.

## 7. Non-functional requirements
- **Speed**: scan-to-confirmation well under one second, ideally a few hundred milliseconds.
- **Concurrency**: at least 10 staff scanning at the same time against one central database on a VPS, with no lost or double-counted points. The schema's `record_scan` function already serialises scans per activity and enforces duplicates at the database level; keep that logic server-side.
- **Reliability**: every scan must be confirmed as saved. If the phone is offline, queue scans locally with a client-generated scan ID and the original scan time, and sync when back online. The scan ID makes retries safe.
- **Security**: authentication, role-based access, hashed passwords and access code, encrypted chip data, and an audit trail of every point change (who, when, how, which activity and team). `point_audit` is the source of truth; `participant_score` is a cached total updated in the same transaction.
- **Testing**: unit, integration, and load tests (simulating many concurrent scans, including duplicates and retries), plus a plan for testing on real NFC hardware at the venue.

## What I want from you now
1. Clarifying questions and assumptions.
2. Recommended tech stack (backend API, Android framework with NFC and camera QR support, web frontend, hosting on a VPS) with brief justification.
3. High-level architecture, including how the phone talks to the server and handles offline mode.
4. Review of the attached schema: anything missing or risky.
5. A phased build plan (MVP first, then enhancements) with the main risks per phase.
6. The testing strategy.

Don't write implementation code yet.
