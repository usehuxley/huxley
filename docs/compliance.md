# Compliance

The governance, risk and compliance module (`grc`) tracks compliance with frameworks, for your clients and for your own MSP (design doc §8.18, ADR-096). This page covers frameworks, controls, compliance programs, evidence, assessments, risk, policies and vendor risk.

Turn the module on in **Settings → Modules**. Its pages are under **Advisory** on the rail.

## The compliance overview

**Advisory → Compliance Overview** shows every program's posture by framework, weakest first, and what needs attention:
- evidence expiring within 30 days
- findings past their date
- risks above appetite
- evidence requests open
- policies due for review, or not yet read by everyone asked
- vendors due for review, or with expired documents

## Frameworks

A framework is a standard or regulation you track against, such as NIST CSF or HIPAA. Each one has **versions**, and each version has its **requirements** as a tree: headings (CSF's functions and categories, SP 800-53's families) and the requirements under them that you implement and assess.

### Built-in frameworks

These ship with Huxley, because their text may be shared freely:

| Framework | Version | Notes |
|---|---|---|
| NIST Cybersecurity Framework | 2.0 | 106 subcategories, in six functions |
| NIST SP 800-53 | Rev. 5.2.0 | With the SP 800-53B **Low**, **Moderate** and **High** baselines as profiles |
| NIST SP 800-171 | Rev. 3 | 97 requirements for protecting CUI |
| HIPAA Security Rule | 2013 | Standards with their required and addressable implementation specifications. The statements summarize the regulation. |

Install one from **Advisory → Frameworks**. The NIST frameworks come straight from NIST's own OSCAL files.

Frameworks whose text is copyrighted, such as ISO/IEC 27001, SOC 2, PCI DSS and the CIS Controls, don't ship with Huxley. Import your licensed copy instead.

CMMC 2.0 Level 2 is assessed against SP 800-171 **Rev. 2**, which NIST doesn't publish in OSCAL. Until it does, import it from your own copy as CSV.

### Importing a framework

**Import a Framework** takes one of these files:
- **An OSCAL catalog** (JSON), the format NIST and others publish controls in. Withdrawn controls are left out, and parameters read the way NIST prints them, e.g. `[Assignment: organization-defined time period]`.
- **A Huxley framework file** (JSON, `"format": "huxley.framework/v1"`), as below.
- **A CSV**, with a header row naming its columns:

  | Column | |
  |---|---|
  | `ref` | Required. The framework's identifier, e.g. `A.5.1`. |
  | `title` | |
  | `statement` | What the requirement says. |
  | `guidance` | |
  | `kind` | What this level is called, e.g. *Clause* or *Control*. |
  | `parent` | The `ref` of a row above it. |
  | `assessable` | `no` for headings. The default is `yes`. |

  A CSV needs a **key** (e.g. `iso-27001`), **name** and **version** given with the import.

The key identifies the framework across versions. Importing a new version adds it beside the old one and makes it **current**: the version new compliance programs use. Controls mapped to the old version are mapped to the new one wherever a requirement's ref is the same. You can make an older version current again from its page.

A version doesn't change once it's imported. Importing the same file again does nothing, and importing different text under the same version number is refused, so programs that use a version keep meaning what they meant.

Packs can carry frameworks too (`frameworks/<key>.json`, see [Packs](./packs.md)).

### A Huxley framework file

```json
{
  "format": "huxley.framework/v1",
  "key": "house-standards",
  "name": "House standards",
  "version": "2026",
  "publisher": "Contoso MSP",
  "licence": "Internal use",
  "profiles": [{ "key": "core", "name": "Core", "requirements": ["ID-1"] }],
  "requirements": [
    {
      "ref": "ID",
      "title": "Identity",
      "assessable": false,
      "children": [
        { "ref": "ID-1", "title": "MFA", "statement": "Every account uses MFA." },
        { "ref": "ID-2", "title": "Access reviews", "statement": "Access is reviewed quarterly." }
      ]
    }
  ]
}
```

A version can have up to 5,000 requirements, nested up to 8 deep.

## Controls

A control is something you do: *MFA for every user*, *Immutable backups*, *Quarterly access reviews*. Map it to the requirements it meets, in as many frameworks as it meets, and it counts towards each of them. One MFA control can meet CSF `PR.AA-03`, SP 800-53 `IA-2(1)` and HIPAA `164.312(d)` at once.

- **Advisory → Controls** lists them, with how many requirements each maps to in each framework.
- On a control, **Map to requirements** searches the current version of every framework by ref or wording.
- On a framework, **Map** beside a requirement picks the control that meets it, and **Only unmapped** shows what no control covers yet.
- A requirement's page shows its full statement and guidance, and its controls.

Headings can't be mapped. A control that programs track can't be deleted, but you can make it inactive.

## Compliance programs

A program is one organization's compliance against the frameworks it follows: a client's HIPAA program, or your MSP's own SOC 2 work (ADR-097). Start one from **Advisory → Programs**, or see a client's on the **Compliance** tab of their client page.

### Frameworks and applicability

Add each framework version the program follows, optionally with a **profile**, such as SP 800-53's Moderate baseline. With a profile, only the requirements in it apply until you say otherwise. Without one, every requirement applies.

On **Requirements**, mark any requirement as applying or not. A requirement that doesn't apply needs a reason, which goes on the Statement of Applicability. **As the framework profile says** undoes your decision.

### Controls and the responsibility matrix

The program's **controls** are the active controls mapped to requirements that apply. For each one, record:
- its **status**: not started, planned, partly in place, implemented, or not applicable here;
- whose **responsibility** it is: your MSP's, the client's, shared, or a named third party's;
- an **owner**, a **target date**, and how it's done.

The **Controls** tab is the shared responsibility matrix: what you do, what the client does, and what you do together.

### Requirement status and the score

A requirement's status follows the controls mapped to it, leaving out those not applicable in the program:

| Status | When |
|---|---|
| Met | Every control is implemented. |
| Partly met | Some controls are implemented or partly in place. |
| Not met | None of them are yet. |
| Gap | No control maps to it: map one, or decide it doesn't apply. |
| Not applicable | It doesn't apply in this program. |

Each framework's **score** is the share of applicable requirements that are met, with partly met ones counting half.

### Client sign-off

Ask the client to sign off the matrix with **Ask the Client to Sign Off** on the **Controls** tab (ADR-098). Their approvers and admins see the request under **Compliance** in the client portal, read who does what, and sign by typing their name and agreeing. `grc.signoff_requested` fires when you ask, so a workflow can email them, and `grc.matrix_signed` fires when they sign.

Each sign-off keeps the matrix exactly as signed. If a control's responsibility changes afterwards, the Controls tab shows **Responsibilities changed since**, and you can ask again. Progress on a control, such as a status moving to implemented, doesn't need a new sign-off.

### Evidence

Open a control from a program's **Controls** tab to see its evidence there (ADR-099). Evidence is one of:
- a **note**, such as what you checked and how;
- a **link**, such as a report in another system;
- a **file**, scanned for malware like other uploads and always downloaded rather than shown in the browser;
- a **test result**, recorded by an automated test.

Each piece can be **valid until** a date. Evidence isn't changed once it's kept. To update it, **Replace** it with newer evidence, and the old piece stays in the history marked as replaced. The matrix shows each control's current evidence, and how much has expired.

The **Compliance reminders** pack (Settings → Packs) runs every morning and tells each program's owner about evidence that expires within 14 days, once per piece. It uses the **Find expiring evidence** step (`core.grc.expiring_evidence`), which raises `evidence.expiring`.

### Asking the client for evidence

Some evidence only the client has: training certificates, a signed policy, a report from their own systems. On the program's **Requests** tab, **Ask for evidence** for a control, from a named contact or from any of the company's approvers and admins, optionally by a date (ADR-100). `evidence.requested` fires, so a workflow can email them.

They answer under **Compliance** in the portal with a file, a note, or both (`evidence.submitted`). Files are scanned like other uploads. An answer isn't evidence until you review it:
- **Accept as Evidence** keeps it as the control's evidence (source *portal*), optionally valid until a date.
- **Send Back** returns it to the client with a note saying what's needed instead.
- **Cancel the Request** withdraws it.

### Automated control tests

A **control test** is a workflow that checks a control on its own schedule, for example a daily check that every Microsoft 365 user has MFA, and records what it found:
1. On the control's page in the program, **Add the Test**: its name, how many days a pass counts as evidence, and optionally the workflow.
2. In the workflow, end with **Record a control test** (`core.grc.record_test`), passing the test's ID (shown on the test), whether it `passed`, a `summary`, and the `data` behind the result.

The first workflow to record a result for a test becomes the test's workflow.

**Built-in tests.** For Microsoft 365, start the workflow from a template: a test without a workflow links to them, with its ID filled in. Each runs every morning through the Microsoft Graph integration (version 1.5 or later, with the permissions named):

| Template | Passes when | Graph permission |
|---|---|---|
| MFA registered for every Microsoft 365 user | every member account has MFA registered | UserAuthenticationMethod.Read.All (Entra ID P1 or P2) |
| Every Entra ID admin has MFA | every account with an admin role has MFA registered | UserAuthenticationMethod.Read.All (Entra ID P1 or P2) |
| MFA is enforced in Entra ID | security defaults are on, or an enabled Conditional Access policy requires MFA | Policy.Read.All |
| Intune devices are compliant | every managed device reports compliant | DeviceManagementManagedDevices.Read.All |
| Intune devices are encrypted | every managed device reports its storage encrypted | DeviceManagementManagedDevices.Read.All |

The **Huxley Agent** has one too, which needs no integration: *only signed, approved code runs on endpoints*. It passes when a policy signed by an offline root is in force, approvals need both halves (passkey and post-quantum), and no device refused a task in the last 30 days. It records the agent's evidence snapshot with the result ([agents.md](./agents.md#evidence-for-audits-and-grc)).

The data behind each result (for example, the accounts without MFA) is kept with the evidence.

Each result becomes the control's evidence, replacing the test's last result. A pass is valid for the test's validity period. A failure raises `control.failed`, which a workflow can turn into a ticket. **Pause** a test to stop recording its results.

### Statement of Applicability

The **Statement of Applicability** link on each framework downloads a CSV: every requirement, whether it applies and why not, its status, and the controls behind it with theirs.

## Assessments and findings

An **assessment** evaluates a program against one of its frameworks at a point in time: a self-assessment, internal audit, readiness review, or external audit (ADR-102). Start one from the program's **Assessments** tab.
- Each requirement that applies is marked **met**, **partially met**, **not met**, or **not applicable**, with notes. Each starts with a suggestion from the program's controls (an implemented control suggests met, and so on), shown beside it until you answer.
- **Complete It** when every requirement is answered, or take the suggestions for anything left. Its score is frozen then: met, with partially met counting half, over what applies. Earlier assessments stay, so you can compare them.
- Completing can raise a **finding** for each requirement not met (severity high) or partially met (moderate).

Findings are the program's **plan of action and milestones (POA&M)**, on its **Findings** tab:
- Each has a severity, status (open, in progress, resolved, or covered by an accepted risk), owner, due date, milestones, and a resolution, which is needed to mark it resolved.
- Overdue findings are marked.
- **Raise a Risk** turns a finding into a risk on the register, linked to it.
- **POA&M** downloads it as CSV.

`assessment.completed`, `finding.created` and `finding.resolved` let workflows act on them, for example opening a ticket for each high finding.

## Auditor access

On a program's **Details** tab, **Auditor access** makes a read-only link for an auditor (ADR-104). Whoever opens it, without signing in, sees:
- each framework's score and Statement of Applicability;
- the controls, whose responsibility each is, and how it's done;
- the current evidence, with files to download.

A link works for 1 to 90 days, can be turned off any time, and its token is shown only when it's made. Every view and download goes in the audit log, and the program shows how many views each link has had.

## Questionnaires

**Advisory → Questionnaires** holds cyber-insurance applications and the security questionnaires customers and vendors send (ADR-103).
1. **Start a Questionnaire** for an organization, optionally choosing the compliance program to answer from. Type the questions one per line, or upload a CSV with a `question` column (and optionally `section`).
2. **Suggest Answers** matches each unanswered question to controls by the words they share (or uses the controls already linked to it). It then drafts an answer from how those controls stand in the program, for example "Yes. MFA for every user (IAM-01): in place; evidence: Entra MFA report." Questions nothing matches stay unanswered.
3. Check each suggestion. Tick **Use this** to take it, or write the answer yourself. Nothing is answered without someone doing it.
4. **Mark Submitted** once it's sent. The answers are then kept as they were. **CSV** downloads the questions and answers.

## Risks

**Advisory → Risks** is the risk register: each client's risks, and your own (ADR-101). A risk belongs to an organization, and optionally to one of its compliance programs.

### Scoring

Each risk is scored on a **risk matrix**: likelihood × impact.
- The **inherent** score is before treatment. The **residual** score is after it. The current score is the residual one when it's set, and the inherent one otherwise.
- The matrix's **bands** name each score (Low, Medium, High, Critical), and its **appetite** is the score above which a risk needs treatment. Risks above it are marked **Above appetite**.
- Two matrices ship, a 5 × 5 (the default, appetite 9) and a 3 × 3. Administrators with `grc:manage` can change them or add others through the API (`/api/v1/grc/risk-matrices`).

The **heat map** shows how many risks sit at each likelihood and impact, by current score.

A risk's **category** is picked from the **Risk Categories** list, which administrators with `grc:manage` keep with **Risk Categories** on the **Risks** page (API: `/api/v1/picklists/risk-categories`). Renaming a category renames it on the risks that use it.

An optional yearly loss estimate (low to high) can go on each risk.

### Treatment

A risk's treatment is one of:
- **mitigate**, with the controls that treat it;
- **transfer**, to someone named, such as an insurer and policy;
- **avoid**;
- **accept**.

Link the **controls** that treat it and the **assets** it affects (from the CMDB). Write the plan, and set the residual score once it's in place.

### Client acceptance

When a client chooses not to fix a risk, ask a named contact to accept it, under **Client acceptance** on the risk's page. You describe the risk in business terms (what could happen, what it could cost, what fixing it would take) and set when the acceptance lapses.
- The contact sees it under **Compliance** in the portal, in **Risks for you to decide**. They accept it by typing their full name, or decline it.
- Accepting sets the risk's status to **accepted** and its treatment to accept, and records who accepted it, when, and from where. That's your record that it was the client's decision.
- When the acceptance lapses, the risk goes back to **identified**, and its review is due.
- You can withdraw an acceptance, whether it's waiting or already given.

### Reviews

Each risk has a review interval (90 days by default). **Mark Reviewed** sets the next review. The **Compliance reminders** pack tells each risk's owner when a review is due within a week, when a client's acceptance is about to lapse, and when one has. It uses the **Find risk reviews due** step (`core.grc.risk_reviews`).

## Policies

**Advisory → Policies** holds each organization's policies, a client's or your own (ADR-105).
- **Start a Policy** from a template (acceptable use, access control, incident response, backup, business continuity), with the organization's name filled in, or from a blank page. Policies are written in Markdown.
- **Versions:** edit the draft, then **Approve** and **Publish** it (approving and publishing need `grc:manage`). Editing a published policy starts a new version; the published one stays until the new one is published.
- **Who's read it:** ask the organization's contacts (everyone with portal access, or chosen ones) and staff to read the published version. Contacts read it under **Policies** in the portal, and staff under **Advisory → Policies to Read**. Each records that they've read it with their name. The policy shows who has, and who hasn't yet.
- Link the **controls** a policy supports. Each policy has a review interval (a year by default): **Mark Reviewed** sets the next review, and the **Compliance reminders** pack (the **Find policy reviews due** step, `core.grc.policy_reviews`) tells the owner when one is due, with how many haven't read it.

`policy.published`, `policy.attestation_requested` (with the contacts and staff asked, so a workflow can email them), `policy.attested` and `policy.review_due` let workflows act on them.

## Vendor risk

**Advisory → Vendor Risk** (the **Vendor Risk Register**) lists the third parties you and your clients depend on, most critical first (ADR-106). Each entry is one organization's assessment of a vendor in the shared [vendors directory](vendors.md) (ADR-132): pick the vendor from the directory, or type a new name to add it there. A client's assessment marks the vendor as used by that client. Each vendor's assessments are on its **Risk** tab, one per organization.
- Each assessment has a **criticality** (low to critical), what they provide, the **data they handle**, an owner, and a review interval (a year by default). **Mark Reviewed** sets the next review. Offboarded vendors drop out of the list. The vendor's name, website and contact details are kept in the directory.
- Keep their **documents** (SOC 2 reports, ISO and insurance certificates, DPAs, pen test reports, completed security questionnaires) with a **valid until** date. Uploads are scanned like other files. Expired documents are flagged on the vendor and in the list.
- **Risks about a vendor:** a risk can name a vendor of the same organization. The vendor shows its risks, with a link to add one.
- The **Compliance reminders** pack's weekly vendor workflow (the **Find vendor reviews due** step, `core.grc.vendor_reviews`) tells each vendor's owner when a review is due or a document expires within 30 days, once each (`vendor.review_due`, `vendor_document.expiring`).

Reading vendor risk needs `grc:read` at the organization, and keeping it needs `risk:manage`. Picking a vendor from the directory needs `vendor:read` (or the vendor already being used by the organization).

## Permissions

| Permission | Where | Allows |
|---|---|---|
| `grc:read` | Organization | Seeing frameworks and controls, and the programs there |
| `grc:assess` | Organization | Starting programs, deciding applicability, and recording how controls are implemented |
| `risk:manage` | Organization | Keeping the risk register, and asking clients to accept risks |
| `grc:manage` | Instance | Importing frameworks, keeping the control set and its mappings, and risk matrices |

Technicians have `grc:read`, `grc:assess` and `risk:manage`; read-only users have `grc:read`.

## API and events

The API is under `/api/v1/grc` (the `compliance` tag in the API reference). Importing a framework emits `grc.framework_imported`. Creating and changing controls emits `grc.control_created` and `grc.control_updated`. Programs emit `grc.program_created`, `grc.applicability_changed`, `control.status_changed` when a control's status changes in a program, `grc.signoff_requested` and `grc.matrix_signed`. Risks raise `risk.created`, `risk.score_changed`, `risk.review_due`, `risk.accepted`, `risk_acceptance.requested`, `risk_acceptance.declined`, `risk_acceptance.expiring` and `risk_acceptance.expired`. Evidence raises `evidence.added`, `evidence.expiring`, `evidence.requested`, `evidence.submitted` and `control.failed`. Every change is audited.
