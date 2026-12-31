# Compliance

Compliance tracks how well an organization meets the frameworks it follows, such as NIST CSF or HIPAA, for your clients and for your own MSP. It also holds the risk register, policies people must read, security questionnaires, and the risk of the vendors you depend on.

**Who this is for:** compliance staff and vCISOs who run compliance programs and keep the risk register, technicians who record how controls are implemented, and everyone asked to read a policy.

**Before you start:**

- The **Governance, risk and compliance** module must be on (**Settings → Modules**).
- To see compliance pages you need **view compliance** (`grc:read`). To start programs and record how controls are done you need **assess** (`grc:assess`). To keep the risk register you need **manage risks** (`risk:manage`). Technicians have all three.
- Installing frameworks, keeping the control set and risk categories needs **manage compliance** (`grc:manage`), which administrators have.

The pages are in the **Advisory** space on the rail, under **Compliance**: **Compliance Overview**, **Programs**, **Risks**, **Access Map**, **Questionnaires**, **Policies**, **Vendor Risk**, **Policies to Read**, **Frameworks** and **Controls**.

## Words used on this page

- **Framework**: a standard or regulation, such as NIST CSF 2.0 or HIPAA. It's a tree of **requirements**.
- **Control**: something you do, such as "MFA for every user". One control can meet requirements in several frameworks.
- **Program**: one organization's compliance against the frameworks it follows, for example a client's HIPAA program.
- **Evidence**: proof a control is in place: a note, a link, a file or an automated test result.
- **Risk**: something that could go wrong, scored by likelihood and impact.

## See what needs attention

**Advisory → Compliance Overview** shows every program's posture by framework, weakest first, and what needs attention: **Evidence Expiring in 30 Days**, **Findings Overdue**, **Risks Above Appetite**, **Evidence Requests Open**, **Policies** due for review or not yet read by everyone asked, and **Vendors** due for review or with expired documents.

<Screenshot alt="Advisory → Compliance Overview: the Program posture list with framework scores, and cards for Evidence expiring in 30 days, Findings overdue, Risks above appetite, Evidence requests open, Policies and Vendors" />

## Read a policy you've been asked to read

If you've been asked to read a policy, it's under **Advisory → Policies to Read**. You don't need any compliance permission for this.

1. Open the policy and read it.
2. Type **Your full name** and click **I've Read It**.

Clients read theirs in the client portal under **Policies**.

## Run a compliance program

### Start a program

1. Go to **Advisory → Programs** and click **Start a Program**.
2. Choose the **Organization** (a client, or your own MSP), give it a **Name** (for example "HIPAA compliance") and a **Description**, and choose the **Framework** and, if it has them, a **Profile** (for example SP 800-53's Moderate baseline).
3. Click **Start It**.

A client's programs are also on the **Compliance** tab of its client page.

A program page has these tabs: **Overview**, **Requirements**, **Controls**, **Requests**, **Assessments**, **Findings** and **Details**. To follow another framework, use **Add a Framework** on the **Overview** tab.

<Screenshot alt="A compliance program's Overview tab: the framework card with its score and Met / Partly met / Not met / Gaps counts, the Statement of Applicability link, and the Add a framework card" />

### Decide which requirements apply

With a profile, only its requirements apply until you say otherwise. Without one, every requirement applies.

1. Open the **Requirements** tab. Filter by framework or status and click **Show**.
2. Click the requirement's **Applies** (or **Doesn't Apply**) button and choose **Applies**, **Doesn't apply** (type **Why not**; it goes on the Statement of Applicability) or **As the framework profile says**.
3. Click **Save**.

### Record how each control is done

The **Controls** tab is the **responsibility matrix**: every active control mapped to a requirement that applies, with who does it.

1. Click **Change** next to a control.
2. Set its **Status** (**Not started**, **Planned**, **Partly in place**, **Implemented** or **Not applicable**), its **Responsibility** (**MSP**, **Client**, **Shared** or **Third party**, naming the **Third party**), an **Owner**, a **Target date**, and **How it's done**.
3. Click **Save**.

A requirement's status follows the controls mapped to it:

| Status | When |
|---|---|
| **Met** | Every control is implemented |
| **Partly met** | Some controls are implemented or partly in place |
| **Not met** | None of them are yet |
| **Gap (no control)** | No control maps to it: map one, or decide it doesn't apply |
| **Not applicable** | It doesn't apply in this program |

Each framework's **score** is the share of applicable requirements that are met, with partly met counting half.

### Ask the client to sign off the matrix

On the **Controls** tab, click **Ask the Client to Sign Off**. The client's approvers and admins see the request under **Compliance** in the client portal, read who does what, and sign by typing their name. Each sign-off keeps the matrix exactly as signed. If a control's responsibility changes afterwards, the tab shows **Responsibilities changed since**, and you can ask again. Progress on a control (for example, a status moving to implemented) doesn't need a new sign-off.

### Keep evidence

1. On the **Controls** tab, click a control to open it in the program.
2. Under **Evidence**, choose the **Kind of evidence** (**Note**, **Link** or **File**), give it a **Title**, fill in the note, link or file, and optionally **Valid until**.
3. Click **Keep It**.

Evidence isn't changed once it's kept. To update it, click **Replace** and add the newer evidence; the old piece stays in the history marked **Replaced**. Files are scanned for malware and always downloaded rather than shown in the browser. The matrix shows each control's current evidence and how much has expired.

### Ask the client for evidence

Some evidence only the client has, such as training certificates or a report from their own systems.

1. Open the **Requests** tab. Under **Ask for Evidence**, choose the control in **For control**, who to **Ask** (a contact, or **Any approver or admin**), **What you need** (for example "Last month's backup report"), any **Instructions** and a **Due** date.
2. Click **Ask**.

The client answers under **Compliance** in the portal with a file, a note or both. An answer isn't evidence until you review it:

- **Accept as Evidence** keeps it as the control's evidence, optionally valid until a date.
- **Send Back** returns it with a **Note (to send it back)** saying what's needed instead.
- **Cancel the Request** withdraws it.

### Automated control tests {#automated-control-tests}

A control test is a workflow that checks a control on a schedule, for example every morning, and records the result as evidence.

1. Open a control in the program. Under **Automated Tests**, give it a **Test name** (for example "MFA registered for every user"), how many days a pass counts as evidence (**Valid for (days)**), and its **Workflow** (or **Choose later**).
2. Click **Add the Test**.
3. If it has no workflow yet, **Start its workflow from a template:** with the test's ID filled in, or write your own ending in the **Record a control test** step.

Each result becomes the control's evidence, replacing the test's last result. A pass is valid for the test's validity period; a failure shows **Test failing** on the matrix and raises an event a workflow can turn into a ticket (the [Compliance reminders](#reminders) pack has one, off until you turn it on). **Pause** stops recording results; **Resume** starts again.

**Built-in test templates.** For Microsoft 365, through the Microsoft Graph integration (version 1.5 or later):

| Template | Passes when | Graph permission |
|---|---|---|
| MFA registered for every Microsoft 365 user | every member account has MFA registered | UserAuthenticationMethod.Read.All (Entra ID P1 or P2) |
| Every Entra ID admin has MFA | every account with an admin role has MFA registered | UserAuthenticationMethod.Read.All (Entra ID P1 or P2) |
| MFA is enforced in Entra ID | security defaults are on, or an enabled Conditional Access policy requires MFA | Policy.Read.All |
| Intune devices are compliant | every managed device reports compliant | DeviceManagementManagedDevices.Read.All |
| Intune devices are encrypted | every managed device reports its storage encrypted | DeviceManagementManagedDevices.Read.All |

The **Huxley Agent** has one that needs no integration: *only signed, approved code runs on endpoints*. It passes when a policy signed by an offline root is in force, approvals need both halves (passkey and post-quantum), and no device refused a task in the last 30 days. It records the agent's evidence snapshot with the result (see [Huxley Agent](agents.md#evidence-for-audits-and-grc)).

### Download the Statement of Applicability

On the **Overview** tab, **Statement of Applicability** on each framework downloads a CSV: every requirement, whether it applies and why not, its status, and the controls behind it.

<Video title="Running a compliance program" summary="60–90s: start a HIPAA program for a client, mark one requirement as not applying with a reason, set a control to Implemented with Shared responsibility, keep a link as evidence, then download the Statement of Applicability" />

## Assess a program and track findings

An **assessment** evaluates a program against one framework at a point in time.

1. On the program's **Assessments** tab, click **Start an Assessment**.
2. Choose the **Framework**, give it a **Name** (for example "Q4 self-assessment"), choose the **Kind** (**Self-assessment**, **Internal audit**, **Readiness review** or **External audit**) and the **Assessor** (for example the audit firm), and click **Start It**.
3. Mark each requirement **met**, **partially met**, **not met** or **not applicable**, with notes. Where the controls suggest a different answer, it shows as **The controls suggest:**. Click **Save Results** as you go.
4. Under **Complete the Assessment**, tick **Take the controls' suggestion for anything not answered** if you want, leave **Raise a finding for each requirement not met or partially met** ticked, and click **Complete It**.

The score is frozen when it's complete. Earlier assessments stay, so you can compare them.

**Findings** are the program's plan of action and milestones (POA&M), on the **Findings** tab:

- Click **Add a Finding**, or open one, to set its **Severity**, **Status** (**Open**, **In Progress**, **Resolved** or **Covered by an accepted risk**), **Owner**, **Due** date, **Milestones** and **Resolution** (needed to mark it resolved). Overdue findings are marked.
- **Raise a Risk** turns a finding into a risk on the register, linked to it.
- **POA&M** downloads the findings as CSV.

## Give an auditor read-only access

1. On the program's **Details** tab, under **Auditor Access**, type who it's **For** (for example the audit firm) and how many **Days** it works (1 to 90).
2. Click **Make a Link** and copy the link. It's shown only once.

Whoever opens the link, without signing in, sees each framework's score and Statement of Applicability, the controls with whose responsibility each is and how it's done, and the current evidence with files to download. **Turn Off** stops a link at once. Every view and download goes in the audit log, and the program shows how many views each link has had.

## Keep the risk register {#risks}

**Advisory → Risks** is the risk register: each client's risks, and your own. It shows a **Heat Map** (likelihood up, impact across) and the list; risks over the appetite are marked **Above appetite**, and those due for review **Review due**.

### Add a risk

1. Click **Add a Risk**.
2. Choose the **Organization**, give it a title in **Risk** (for example "Ransomware on the file server") and a **Description**, choose the **Matrix**, its **Likelihood** and **Impact**, and optionally **About a vendor**.
3. Click **Add It**.

### Score and treat a risk

Open the risk. Each risk is scored as likelihood × impact:

- **Inherent likelihood** and **Inherent impact** are before treatment; **Residual likelihood** and **Residual impact** after. The current score is the residual one when set, otherwise the inherent one.
- The matrix's bands name each score (Low, Medium, High, Critical), and its appetite is the score above which a risk needs treatment.

Then set:

- **Status**: **Identified**, **Being treated**, **Accepted by the client** or **Closed**.
- **Treatment**: **Mitigate**, **Transfer (insurance, a vendor)** (name it in **Transferred to**), **Avoid** or **Accept**, and the **Treatment plan**.
- **Category**, **Owner**, **Review every (days)** (90 by default), and an optional **Yearly loss, low** and **Yearly loss, high**.
- **Controls that treat it** and **Assets it affects**.

Click **Save**. To link it to a program, set **Program**. When you've reviewed a risk, click **Mark Reviewed** to set its next review.

### Ask a client to accept a risk

When a client chooses not to fix a risk, record that it was their decision.

1. On the risk, under **Client Acceptance**, choose who to **Ask**, describe **The risk, in business terms** (what could happen, what it could cost, what fixing it would take), and set **Until** when the acceptance lasts.
2. Click **Ask Them to Accept It**.

The contact sees it under **Compliance** in the portal, in **Risks for You to Decide**, and accepts by typing their full name, or declines. Accepting sets the risk to accepted and records who accepted it, when and from where. When the acceptance lapses, the risk goes back to **Identified** and its review is due. **Withdraw** cancels an acceptance, waiting or given.

<Screenshot alt="A risk's page: the scores with an Above appetite badge, the Treatment and Treatment plan fields, Controls that treat it, and the Client acceptance card with Ask, The risk in business terms, Until and the Ask Them to Accept It button" />

## Write and publish policies {#policies}

**Advisory → Policies** holds each organization's policies, a client's or your own.

1. Click **Start a Policy**. Choose the **Organization**, give it a **Title**, and choose **Start from** a template (acceptable use, access control, incident response, backup, business continuity), filled in with the organization's name, or **A blank page**. Click **Start It**.
2. Edit the **Policy text (Markdown)**, say **What changed**, and click **Save the Draft**.
3. Click **Approve**, then **Publish** (both need `grc:manage`).
4. To change a published policy, use **Revise It**: say **What changed** and click **Start a Revision**. The published version stays until the new one is published.

**Who's read it.** Under **Who's Read It**, tick **Everyone at** the organization **with portal access** or chosen contacts, and any **Staff teams** (everyone active in them) or **Staff** (including **Me**), and click **Ask Them to Read It**. Staff find it under **Advisory → Policies to Read**. The list shows who has read it and who hasn't (**Not yet**).

**Have it signed.** With the **Document Signing** module on, **Send for Signature** next to **Ask Them to Read It** sends the same people the policy as a PDF to sign instead. When they've all signed, each shows as **Signed** with a link to the signed copy. See [Document signing](signing.md#policies). The **PDF** button at the top downloads the policy's published version.

Also on the policy: its **Category**, **Owner** and **Review every (days)** (a year by default), the **Controls it supports**, **Mark Reviewed** to set its next review, and **Retire** to stop using it.

## Answer a security questionnaire

**Advisory → Questionnaires** holds cyber-insurance applications and the security questionnaires customers and vendors send you.

1. Click **Start a Questionnaire**. Give it a **Name** (for example "Cyber insurance renewal 2027"), choose who it's **For**, **Who's asking**, a **Due** date, and optionally the program to **Answer from program**. Type the **Questions, one per line**, **Or a CSV** with a `question` column (and optionally `section`). Click **Start It**.
2. Click **Suggest Answers**. Huxley matches each unanswered question to controls by shared words and drafts an answer from how those controls stand in the program, for example "Yes. MFA for every user (IAM-01): in place; evidence: Entra MFA report." Questions nothing matches stay unanswered.
3. Check each **Suggested:** answer. Tick **Use this** to take it, or write your own. Click **Save Answers**. Nothing is answered without someone doing it.
4. Click **Mark Submitted** once it's sent. The answers are then kept as they were. **CSV** downloads the questions and answers.

## Assess your vendors {#vendor-risk}

**Advisory → Vendor Risk** (the **Vendor Risk Register**) lists the third parties you and your clients depend on, most critical first. Each entry is one organization's assessment of a vendor in the shared [vendors directory](vendors.md).

1. Click **Add a Vendor**. Choose **Whose vendor** it is (your MSP or a client), pick the **Vendor** from the directory, or choose **A new vendor** and type its **Name** and **Website**, say **What they provide** (for example "Offsite backup") and its **Criticality**. Click **Add It**.
2. Open the vendor's **Risk** tab to keep the assessment: **Data they handle**, **Owner**, **Review every (days)** (a year by default), and **Mark Reviewed** after a review.
3. Under **Documents**, keep their **SOC 2 report**, **ISO certificate**, **Insurance certificate**, **Data processing agreement**, **Penetration test** or **Security questionnaire** with a **Valid until** date. Uploads are scanned like other files. Expired documents are flagged on the vendor and in the list.

A risk can name a vendor (**About a vendor**); the vendor's **Risk** tab shows its risks. Offboarded vendors drop out of the list. A client's assessment marks the vendor as used by that client.

Reading vendor risk needs `grc:read` and `vendor:read`; keeping it needs `risk:manage`.

## Map access and blast radius {#access-map}

**Advisory → Access Map** maps the SaaS connections, enterprise apps, identities and endpoint agents an organization depends on, what each can reach, and what a compromise of one would take with it. Choose the **Organization** at the top: your MSP or a client. Each organization has its own map.

### Fill the map

- Click **Import From Huxley** to add what Huxley already knows: Huxley itself (it holds every connection's credentials), each **connection** the organization uses (its own and ones shared from your MSP), the API each one reaches, each **Huxley Agent** device and the device it runs on, the vendors in its [vendor-risk register](#vendor-risk), and its **SaaS tenant** and **application** assets. The auth mechanism, OAuth scopes, credential storage, tenancy and last use come from the connection; an agent's privilege comes from its ceiling and whether its key is in a TPM. Run it again at any time: it refreshes what Huxley knows, keeps what you set (owner, MFA, classification, criticality, notes), and disables nodes whose record is gone. A node the import disabled is enabled again when its record comes back (its page says **Disabled: its record is gone**); a node you disabled stays disabled.
- The same click also reads the organization's **identity providers**, through its own connections to them (see [Read identity providers](#access-map-identity-providers) below): Entra ID enterprise apps and Google Workspace OAuth apps, with what they've been granted, and the privileged users, groups and admin roles.
- To refresh maps every night, install the **Compliance reminders** pack: its **Refresh access maps from Huxley** workflow runs the import at 2:00 for every organization whose map has been started (has at least one node). The **Refresh access maps** workflow step (`core.grc.access_map_sync`) does the same in your own workflows, for one organization or all of them.
- Click **Add a Node** for anything else: identities no identity provider reports (service accounts, local admins), enterprise apps and OAuth apps no identity provider connection reports, tenants, systems and data stores.
- Click **Add an Edge** (or **Add an Edge** on a node) to say how one node reaches another. On a node's page, the pencil beside an edge changes its **Privilege**, **Scopes** and **Used scopes**. An edge an import made and you changed is left as you set it by later imports.

| Edge | Means | A compromise of the first node… |
|---|---|---|
| **Can act as** | It can impersonate or sign in as the other | controls the other |
| **Has scope on** | It holds a grant on the other, at a privilege | controls the other at **Admin** or **Owner**; with **Read** or **Write** it reaches the other's data but goes no further |
| **Stores credential for** | It holds the other's credential | controls the other |
| **Runs on** | An agent or app runs on a system | reaches the system at the edge's privilege (an agent allowed to run scripts: **Admin**); and whoever controls the system controls what runs on it |
| **Federates sign-in to** | An identity provider signs users in to the other | controls the other |

### Read identity providers {#access-map-identity-providers}

Import From Huxley (and the nightly **Refresh access maps from Huxley**) reads each connection the organization **owns** to the **Microsoft Graph** integration (`msgraph`, Entra ID) or the **Google Workspace** integration (`googleworkspace`). Each one adds a **tenant** node, a node per app, and an edge from each app to the tenant: **Has scope on**, with the app's granted scopes and a privilege worked out from them. Only GET calls are made.

The privilege follows what the scopes allow. Read-only ones (`Directory.Read.All`, `AuditLog.Read.All`, `drive.readonly`) give **Read**. Permissions that can change who holds what (`Directory.ReadWrite.All`, `Directory.AccessAsUser.All`, `RoleManagement.ReadWrite.Directory`, `AppRoleAssignment.ReadWrite.All`, `Application.ReadWrite.All`, `User.ReadWrite.All`, Google's role management, full access) give **Owner**. Other tenant-wide write permissions and admin scopes give **Admin**, and the rest give **Write**. A Google domain-wide delegation client reaches every user's data, so it is one level higher than a user's grant of the same scopes.

It also adds the **privileged identities**, so escalation paths run through people, not only apps:

- A **Role** node per admin role someone holds over the whole tenant, with an edge **Has scope on** the tenant at the role's privilege. Global Administrator, Privileged Role Administrator, Privileged Authentication Administrator and Google's super admin are **Owner**. Reader roles are **Read**, and other administrator roles are **Admin**.
- An **Identity** node per user holding a role (**Can act as** the role), and a **Group** node per group holding one, with its members (**Can act as** the group). A user's privilege is the highest of their roles. A role held only over an administrative unit or organizational unit is listed on the user's page, without an edge.
- **PIM-eligible roles** (Entra ID): a user or group that may activate a role through Privileged Identity Management, but doesn't hold it now, gets a **Can act as** edge marked **eligible**. The graph draws it dashed, and the node's page says *(eligible)*. An eligible role counts towards the user's privilege, the blast radius and escalation paths, because the user can activate it at any time; the user's page lists **Eligible admin roles** apart from active ones. A user who holds a role and is eligible for it too gets one active edge. Reading them needs Entra ID P2 (or ID Governance) and `RoleEligibilitySchedule.Read.Directory`; without them the sync says so and maps only active assignments.
- **What activating takes** (Entra ID): each eligible role's PIM settings are read too: approval, MFA or an authentication context, justification, a ticket number, and the longest activation. The edge's label says *needs approval* or *needs MFA*, and the node's edge list gives the whole requirement (for example *eligible; needs approval and MFA; up to 8 hours*). An eligible edge that needs approval scores lower than one that needs MFA only, and both score lower than an active one; along a compromise path, activating counts as extra effort. When the settings can't be read (they need `RoleManagementPolicy.Read.Directory`), the sync says so and eligible roles score as if held.
- **Groups given app roles** (Entra ID): a group assigned to an enterprise app (one that requires assignment, or has app roles for users) gets a **Has scope on** edge to the app, with the roles as its scopes (*Admin*, or *Default access*) and the privilege they give. Its members are mapped as a role group's are, and its page lists its **App roles**. The 50 groups with the most privileged app roles are read, with a warning when there are more. Microsoft doesn't let a group own an app, so owners are always users or apps.
- **Users given admin app roles** (Entra ID): a user assigned to an enterprise app directly (not through a group) is mapped only when their role there gives control of the app: Admin or Owner, the privilege the map's paths count as taking control. That's a role whose value names a write-everything permission (`Directory.ReadWrite.All`), or whose value or display name says *admin*, *owner* or *superuser*. They get a **Has scope on** edge to the app with all their roles there as its scopes, and their page lists their **App roles**. Users given only ordinary roles or *Default access* aren't mapped, as there can be thousands. At most 200 such users are mapped per tenant, the most privileged first, with a warning when there are more.
- **PIM for Groups** (Entra ID): users eligible to become a member or owner of a group holding a role, or given an app role, get an eligible **Can act as** edge to the group (an owner can add themselves), with the group's own activation settings. The user's page lists **Eligible groups**. It needs `PrivilegedEligibilitySchedule.Read.AzureADGroup` (and `RoleManagementPolicy.Read.AzureADGroup` for the settings), and Entra ID P2 or ID Governance.
- **No P2 or ID Governance licence**: when Graph says the tenant isn't licensed for PIM, the sync maps only active roles and memberships, doesn't try PIM for Groups, and says *the tenant needs Microsoft Entra ID P2 or Microsoft Entra ID Governance* in the import's message and on the tenant node's page (**Licence needed**). A missing permission gets its own warning, naming the permission.
- **Stale eligibility**: when eligibility can't be read just now (Graph times out or fails on its side), the eligible edges from the last sync are kept and marked **stale**, with the users and roles at their ends. The graph draws them faded and the node's page says *stale*, until a sync reads them again. The user's **Eligible admin roles** and **Eligible groups** still list them, marked *(stale)*. When Graph refuses (no permission or licence), eligible edges go, as above.
- **Nested groups** (Google Workspace): the groups inside a group holding a role are read too, each with an edge **Can act as** the group it is in, so the map shows the nesting and the role reaches their members. Up to 5 levels and 100 nested groups are read, each group once (a group that contains itself through others doesn't loop); past that the sync warns and leaves users and groups it didn't reach as they were.
- **Last sign-in**: the user's page shows it under **From Entra ID** or **From Google Workspace** (Google's last login; Entra ID's `signInActivity`, the last successful sign-in, interactive or not, which needs Entra ID P1 or P2 and `AuditLog.Read.All`). When Entra ID's can't be read, the sync says so and keeps each user's last sign-in as it was.
- **No P1 licence**: when Graph says the tenant isn't licensed for the sign-in and MFA registration reports, the sync says *the tenant needs Microsoft Entra ID P1 or P2* in its warnings, the import's message and on the tenant node's page (**Licence needed**), instead of naming a permission. It keeps apps' and users' last sign-in and users' MFA as they were, and doesn't try the other reads that need the same licence.
- An app's **owners** (Entra ID), as users that **Can act as** the app: an owner can add a credential to it and sign in as it. An owner holding no role has no privilege of their own, so an owner of a powerful app shows up as an escalation path.
- MFA: Google's 2-step verification enrollment. In Entra ID, a user who hasn't registered for MFA is **Not enforced**; registration alone doesn't say it's enforced, so registered users keep what you set.
- The 500 most privileged users and 150 groups are mapped, with a warning when there are more.
- When the roles can't be read (missing permissions or scopes), users, groups and roles stay as they were, and the import's message says why.

**Entra ID** (the `huxley/msgraph` pack, 1.8.0 or later; 1.9.0 for activation settings, PIM for Groups and groups given app roles; 1.7.0 for apps only): every enterprise app (service principal) except Microsoft's own first-party apps that hold no grants.

- **Application permissions** (app-role assignments) and **delegated permissions** (OAuth 2.0 permission grants, admin- and user-consented). Microsoft Graph permissions are named as they are (`User.Read.All`); other APIs' have the API's name first (`Office 365 Exchange Online: full_access_as_app`).
- **Auth**: app-only when it has application permissions, delegated when only delegated ones, else SAML or OIDC sign-in from its single sign-on mode. **Admin consent** when an admin consented for everyone, or it has application permissions. **Multi-tenant** (credential held by the vendor) when another tenant owns the app.
- **Owners**, and the **credentials** of the app and its app registration: secrets and certificates, with their names, start and expiry dates. The node's **Credential expires on** is the soonest expiry still to come (or, when all have expired, the last one), and its lifetime is that credential's. Huxley never reads or keeps a secret's value, its hint, or a certificate's key or thumbprint: Graph doesn't return secret values, and only names and dates are copied.
- **Last sign-in** (`servicePrincipalSignInActivities`, a Graph beta report; it needs Entra ID P1 or P2). When it can't be read, the sync says so and keeps each app's last use as it was.
- Disabled apps are disabled on the map.

Give the app registration behind the connection these **application permissions**, all read-only, and grant admin consent:

| Permission | For |
|---|---|
| `Application.Read.All` | Enterprise apps, app registrations, their app-role assignments, owners and credentials' dates, and the groups assigned to them |
| `Directory.Read.All` | Delegated permission grants, the tenant, admin roles, who holds them and their groups' members |
| `AuditLog.Read.All` | Apps' and users' last sign-ins, and MFA registration (with Entra ID P1 or P2) |
| `RoleEligibilitySchedule.Read.Directory` | PIM-eligible role assignments (with Entra ID P2 or ID Governance) |
| `RoleManagementPolicy.Read.Directory` | What activating an eligible role takes (approval, MFA, longest activation) |
| `PrivilegedEligibilitySchedule.Read.AzureADGroup` | PIM for Groups: eligible members and owners of groups holding a role |
| `RoleManagementPolicy.Read.AzureADGroup` | What activating those memberships takes |

**Google Workspace** (the `huxley/googleworkspace` pack, 1.1.0 or later for identities): an OAuth client in a Google Cloud project with the Admin SDK API on; sign the connection in as a super admin. It asks for these scopes:

| Scope | For |
|---|---|
| `https://www.googleapis.com/auth/admin.directory.user.readonly` | The users |
| `https://www.googleapis.com/auth/admin.directory.user.security` | Each user's OAuth tokens (`tokens.list`). Google has no read-only scope for this; Huxley only lists tokens |
| `https://www.googleapis.com/auth/admin.directory.rolemanagement.readonly` | Admin roles and who holds them |
| `https://www.googleapis.com/auth/admin.directory.group.readonly` | The groups holding a role, their members, and the groups nested in them |
| `https://www.googleapis.com/auth/admin.reports.audit.readonly` | Domain-wide delegation and token use, from the audit log |

A connection signed in before the pack's 1.1.0 lacks the role-management and group scopes: sign it in again to grant them. Until then only super admins are mapped.

- An app node per **OAuth client** users have granted tokens to, with the scopes granted across them and how many users have one. Each run reads 1,000 users' tokens. In a bigger domain, the next run goes on from where the last one stopped, and the map shows every user's tokens as last read. A user gone from the domain drops out when a pass over every user ends.
- **Domain-wide delegation** clients, from the admin audit log (`AUTHORIZE_API_CLIENT_ACCESS`, `REMOVE_API_CLIENT_ACCESS`): Google has no API that lists them. The audit log keeps six months, so a client authorized earlier doesn't show up until it's changed; one already on the map stays until the log shows it removed. To add an older one, open the Google Workspace tenant's node and click **Add a Delegation Client**. Enter its client ID and scopes from the Admin console (**Security → API controls → Domain-wide delegation**). The sync keeps it the same way.
- **Last use** and the APIs called, from the token audit log's recent events. A client not seen there keeps its last use.

Neither provider reports which granted scopes an app has used, so **used scopes** stay as you set them.

Each sync refreshes its nodes (name, auth, scopes, consent, tenancy, credentials' dates, last use, status) and keeps what you set (owner, MFA, classification, criticality, notes). Apps no longer reported are **deleted** with their edges, unless you added an edge to or from one, or raised a risk from it: then it's kept, disabled (**Disabled: its record is gone**). A connection that can't be read (signed out, missing permissions) leaves its nodes as they were, and the import's message says why. Deleting the connection removes its nodes on the next sync.

### What each node records

**Auth Mechanism** (OAuth delegated or app-only, API key, basic, bearer token, service account, SAML or OIDC enterprise app, agent certificate, certificate, SSH key, password), **Privilege** (read, write, admin, owner), **Granted Scopes** and **Used Scopes** (granted but unused scopes count as over-privilege), **Tenancy Boundary** (single client, multi-tenant, MSP-wide), **Credential Storage** (Huxley vault, Huxley connection, vendor, local device, hardware-backed), **Credential Lifetime**, **Rotate Every** and **Last Rotated**, **Credential Expires**, **MFA / Conditional Access**, **Admin consent**, **Data Classification Reached** (public, internal, confidential, restricted), **Criticality**, **Exposed to the internet**, **Owner** and **Vendor**. Leave what you don't know as **Not recorded**: unknowns add to the score. Set **Status** to **Disabled** to keep a node out of the analysis.

### Read the scores and the analysis

- **Nodes** lists every node, highest risk first, with its auth, privilege, tenancy, credential storage, **Out** (its out-degree) and how much it **Reaches**. A node's **Risk Score** (0 to 100: Low, Medium, High, Critical) lists each reason with its points, such as **Static secret (API key) +15** or **Reaches every client (MSP-wide) +20**. Edges have scores too.
- **Hubs** ranks nodes by out-degree analysis: what a compromise of each one alone reaches and controls, weighted by the value of what's reached (criticality, data classification and privilege). The top of the list is where one compromise does the most damage: MSP-wide partner connections, identity providers and Huxley itself are typical.
- **Graph** draws the whole map left to right, each edge with its kind and privilege. Each kind of node has its own icon and colour, and its kind is written on it; its border shows its score's band. The legend under the graph lists both. Nodes are ordered to cross as few edges as they can, and each edge's label sits in the gap between columns, above the nodes. With more than 30 edges, point at a node or an edge to see its labels, or turn on **Show All Edge Labels**. It draws the 150 highest-scoring nodes that match the **Kind** filter and search; filter to see others.
- **Escalation Paths** lists ways from a node with little or no privilege to control of an admin or owner, most privilege gained first, with each step.
- A node's page shows **If It's Compromised**: a graph of what it reaches, left to right, and each reached node with its path and whether it's controlled or only readable or writable.
- **Simulate a Compromise** takes any set of nodes as compromised at once, for example "this laptop and the PSA key", and shows the same.
- **Add a Risk** on a node's page adds a [risk register](#risks) entry about it, started from what the map found: the title, a description with its score's reasons, what its compromise reaches and the escalation paths through it, and a likelihood (from its score's band) and impact (from what a compromise of it takes). Change anything before you add it. The node's **Risks** card lists the risks raised from it, and each risk links back to the node. Huxley doesn't raise risks by itself.

Paths through sealed credentials (Huxley's vault and connections, hardware-backed keys) and identities behind MFA count as more effort, and the cheapest path is shown. Huxley alone can only read an agent's inventory: running code on a device needs your approvers' signatures, so Huxley's node doesn't reach the device.

### Tune the scoring

**Scoring** on the Access Map page lists the points each factor adds to a node's or an edge's score, grouped as on a node's **Risk Score** card, with each one's default. Compliance admins (`grc:manage`) can change them for the whole instance (0 to 100 each) and **Reset to Defaults**; every map is rescored with them at once. Anyone who reads compliance can see them.

The points for PIM-eligible edges are first guesses, to tune once you've seen them against real tenants: **Full control once someone approves** (`edge_eligible_approval`, 15) and **Full control once activated, with MFA** (`edge_eligible_mfa`, 22), against 30 for a role held (**Full control of the target**, `edge_control`). An eligible edge that needs neither scores as held. Lower them if eligible admins rank too high next to standing ones, raise them if they're hidden.

Reading the map needs `grc:read` at the organization; adding, changing, importing and adding risks needs `risk:manage`. Clients don't see it in the portal.

## For administrators

### Install or import frameworks

Go to **Advisory → Frameworks**. **Installed** lists what you have; **Built in** offers these, each with **Install** (needs `grc:manage`):

| Framework | Version | Notes |
|---|---|---|
| NIST Cybersecurity Framework | 2.0 | 106 subcategories, in six functions |
| NIST SP 800-53 | Rev. 5.2.0 | With the SP 800-53B **Low**, **Moderate** and **High** baselines as profiles |
| NIST SP 800-171 | Rev. 3 | 97 requirements for protecting CUI |
| HIPAA Security Rule | 2013 | Standards with their required and addressable implementation specifications, summarized |

Frameworks whose text is copyrighted, such as ISO/IEC 27001, SOC 2, PCI DSS and the CIS Controls, don't ship with Huxley; import your licensed copy. CMMC 2.0 Level 2 is assessed against SP 800-171 **Rev. 2**, which NIST doesn't publish in OSCAL; import it from your own copy as CSV.

To import: click **Import a Framework**, choose the **File** (OSCAL JSON, a Huxley framework file, or CSV), and for a CSV give its **Key** (for example `iso-27001`), **Name**, **Version**, **Publisher** and **Licence**. Click **Import**. See [file formats](#framework-file-formats) below.

Importing a new version of a framework adds it beside the old one and makes it **current**: the version new programs use. Controls mapped to the old version are mapped to the new one wherever a requirement's ref is the same. **Make Current** on a framework's page switches back to an older version. A version never changes once imported: importing different text under the same version number is refused.

### Keep the control set

Go to **Advisory → Controls** (changes need `grc:manage`).

1. Click **Add a Control**, give it a **Ref** (for example `IAM-01`), **Name**, **Category** (for example Identity) and **Description**, and click **Add It**.
2. Open the control. Under **Map to Requirements**, search by ref or wording (for example "multi-factor, PR.AA, 164.312"), tick the matching requirements in any framework, and click **Map the Chosen Ones**.

One MFA control can meet CSF `PR.AA-03`, SP 800-53 `IA-2(1)` and HIPAA `164.312(d)` at once. You can also map from the other side: on a framework's page, tick **Only unmapped** and click **Show** to see what no control covers, then **Map** beside a requirement. A requirement's own page shows its statement, guidance and mapped controls. Headings can't be mapped. A control that programs track can't be deleted, but you can make it **Inactive**.

### Risk categories and matrices

On **Advisory → Risks**, click **Risk Categories** (needs `grc:manage`) to keep the list of categories offered on a risk. Type **A new category** to add one. Renaming a category renames it on the risks that use it.

Two risk matrices ship: a 5 × 5 (the default, appetite 9) and a 3 × 3. Change them or add others through the API.

### Reminders

Install the built-in **Compliance reminders** pack (**Settings → Packs**). Its workflows:

- every morning, tell each program's owner about evidence expiring within 14 days, once per piece;
- tell each risk's owner when a review is due within a week, and when a client's acceptance is about to lapse or has;
- tell each policy's owner when its review is due, with how many haven't read it;
- weekly, tell each vendor's owner when a review is due or a document expires within 30 days;
- optionally, open a ticket at the client when an automatic control test fails, and tell the program's owner. This one is off until you turn its trigger on: open **Open a ticket when a control test fails** under **Workflows** and switch its trigger on.

### Client requests

Huxley installs the built-in **Compliance requests** pack when Compliance is turned on, so clients hear about what you ask them for. Its workflows:

- email the contact asked for evidence (or, for a request to **Any approver or admin**, the company's client approvers and admins), with what's needed, the instructions, the due date and a link to the portal; and again when you send an answer back;
- tell the program's owner when the client sends evidence (else people with `grc:assess` at the client);
- email the company's client approvers and admins when you ask them to sign off the matrix;
- email the contact asked to accept a risk, with the statement and when the request expires; and tell the risk's owner when they decline it;
- email each client contact asked to read a policy, and tell each staff member asked.

The emails need email set up (**Settings → Email**) and the portal's address. They're ordinary workflows: open them under **Workflows** to change the wording or who's told.

## Permissions

| Permission | Where | Allows |
|---|---|---|
| `grc:read` | Organization | See frameworks, controls, programs, risks, the access map, policies and questionnaires there |
| `grc:assess` | Organization | Start programs, decide applicability, record how controls are done, keep evidence, run assessments |
| `risk:manage` | Organization | Keep the risk register, vendor risk and the access map, and ask clients to accept risks |
| `grc:manage` | Instance | Install and import frameworks, keep the control set and its mappings, risk categories and matrices, approve and publish policies |

Technicians have `grc:read`, `grc:assess` and `risk:manage`; read-only users have `grc:read`.

## Technical details

### Framework file formats {#framework-file-formats}

**Import a Framework** takes:

- **An OSCAL catalog** (JSON), the format NIST publishes controls in. Withdrawn controls are left out, and parameters read the way NIST prints them, for example `[Assignment: organization-defined time period]`.
- **A Huxley framework file** (JSON, `"format": "huxley.framework/v1"`), as below.
- **A CSV** with a header row naming its columns:

  | Column | |
  |---|---|
  | `ref` | Required. The framework's identifier, for example `A.5.1` |
  | `title` | |
  | `statement` | What the requirement says |
  | `guidance` | |
  | `kind` | What this level is called, for example *Clause* or *Control* |
  | `parent` | The `ref` of a row above it |
  | `assessable` | `no` for headings. The default is `yes` |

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

A version can have up to 5,000 requirements, nested up to 8 deep. Packs can carry frameworks as `frameworks/<key>.json` (see [Packs](packs.md)).

### Workflow steps

| Step | What it does |
|---|---|
| **Record a control test** (`core.grc.record_test`) | Records a test result: the test's ID, whether it `passed`, a `summary` and the `data` behind it. The first workflow to record a result becomes the test's workflow |
| **Find expiring evidence** (`core.grc.expiring_evidence`) | Evidence about to expire; raises `evidence.expiring` |
| **Find risk reviews due** (`core.grc.risk_reviews`) | Risks due for review, and acceptances lapsing |
| **Find policy reviews due** (`core.grc.policy_reviews`) | Policies due for review |
| **Find vendor reviews due** (`core.grc.vendor_reviews`) | Vendor reviews due and documents expiring |
| **Refresh access maps** (`core.grc.access_map_sync`) | Runs the access map's Import From Huxley (with its identity providers) for `org_id`, or for every organization at or below the run's whose map has been started |
| **Ask for evidence** (`core.grc.request_evidence`) | Asks the client of a program for evidence of a control: a `title`, optional `instructions`, `due_on` and the `contact_id` who answers. Raises `evidence.requested` |
| **Ask for a sign-off** (`core.grc.request_signoff`) | Asks the client to sign off a program's control matrix. Raises `grc.signoff_requested` |
| **Ask to accept a risk** (`core.grc.request_risk_acceptance`) | Asks a client contact to accept a risk: the `statement` they accept, and `expires_on`. Raises `risk_acceptance.requested` |
| **Ask to read a policy** (`core.grc.request_attestation`) | Asks client contacts (named, or all with portal access) and staff (users or teams) to read a published policy and confirm it. Raises `policy.attestation_requested` |

### Events

- Frameworks and controls: `grc.framework_imported`, `grc.control_created`, `grc.control_updated`.
- Programs: `grc.program_created`, `grc.applicability_changed`, `control.status_changed`, `grc.signoff_requested` (with `programId`, `name` and `portalLink`), `grc.matrix_signed`.
- Evidence: `evidence.added`, `evidence.expiring`, `evidence.requested` (with `programId`, `programName`, `ownerId`, `requestId`, `controlId`, `title`, `instructions`, `contactId`, `dueOn` and `portalLink`; and `returned` and `note` when an answer is sent back), `evidence.submitted` (with `programId`, `programName`, `ownerId`, `requestId`, `title`, `contactId` and `link`), `control.failed` (with `programId`, `programName`, `controlId`, `controlRef`, `ownerId`, `testId`, `test`, `summary`, `evidenceId` and `link`).
- Assessments: `assessment.completed`, `finding.created`, `finding.resolved`.
- Risks: `risk.created`, `risk.score_changed`, `risk.review_due`, `risk.accepted`, `risk_acceptance.requested` (with `contactId`, `statement`, `expiresOn` and `portalLink`), `risk_acceptance.declined`, `risk_acceptance.expiring`, `risk_acceptance.expired`.
- Policies: `policy.published`, `policy.attestation_requested` (with the contacts and staff asked), `policy.attested` (with `via: signature` and the `envelopeId` when it was signed as a document), `policy.review_due`.
- Vendors: `vendor.review_due`, `vendor_document.expiring`.

Every change is audited.

### API

The API is under `/api/v1/grc` (the `compliance` tag in the [API reference](https://docs.usehuxley.io/api/reference/)). The access map is at `/api/v1/grc/access-map` (with `/simulate`, `/import` and `/scoring`), `/api/v1/grc/access-nodes` and `/api/v1/grc/access-edges` (ADR-160, ADR-161). Risk matrices are at `/api/v1/grc/risk-matrices`; risk categories at `/api/v1/picklists/risk-categories`.
