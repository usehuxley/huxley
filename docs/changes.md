# Changes and problems

Use **changes** to plan, approve and record work that could disrupt a client, such as a server upgrade or a firewall change. Use **problems** to track the underlying cause of repeated incidents until it's fixed. Both are tickets with an extra card, so you work them on the ticket page you already know.

**Who this is for:** technicians and engineers who plan changes, the change advisory board (CAB) that approves them, and service managers who look after problems.

**Before you start:**

- The **Change and problem management** module must be on (**Settings → Modules**). It needs the **Service desk**.
- To see changes and problems you need permission to view tickets (`ticket:read`). To fill them in, submit and implement them, you need permission to work tickets (`ticket:write`).
- To add or remove freeze windows you need permission to set up the service desk (`servicedesk:configure`).
- For approvals, install the built-in **Change approvals** pack (**Settings → Packs**) and switch on its workflow's trigger.

## How a change works

A change is a ticket of the **Change** type. It goes through these steps:

1. You fill in what it is, how risky it is, how you'll do it and when.
2. You **Submit for Approval**.
3. The CAB, and for risky changes the client, approve or reject it.
4. You do the work and **Mark Implemented** with how it went.
5. You write a short review.

Changes come in three types:

- **Standard (pre-approved):** routine and low-risk. It's approved as soon as it's submitted.
- **Normal:** goes through approval.
- **Emergency:** goes through approval, and may go ahead during a freeze.

## Plan a change

1. Go to **Desk → Tickets → New Ticket**, choose the client, and pick **Change** as the **Type**. Give it a **Title** and **Description** and click **Create Ticket**.
2. On the ticket, find the **Change** card.
3. Choose the **Type**.
4. Answer the five **Risk** questions: who would notice, downtime, testing, backout and how familiar the work is. Huxley scores the answers from 0 to 13 as **low** (up to 3), **medium** (up to 7) or **high**.
5. Fill in the **Implementation plan**, **Backout plan** and **Test plan**.
6. Set the **Window starts** and **Window ends**: when the work is planned.
7. Add the **Affected assets**. Under **Affects:** the card lists what else depends on them, from the [dependency map](assets.md).
8. Click **Save Change**.

<Screenshot alt="A change ticket's Change card: Type set to Normal, the five risk questions answered with a Medium risk badge, the implementation, backout and test plans, the window, and two affected assets with what depends on them" />

## Submit a change for approval

Click **Submit for Approval** on the **Change** card. Huxley checks that:

- every risk question is answered and there's a window;
- normal and emergency changes have implementation and backout plans;
- a normal or standard change isn't planned inside a **freeze window**. If it is, move it, or make it an emergency.

Other changes planned at the same time on the same assets are flagged when you submit, but don't stop it.

### Who approves

With the **Change approvals** pack, its *Approve changes (CAB, then the client)* workflow decides each submitted change:

1. **The CAB approves in Huxley.** By default that's everyone with the Administrator role at the change's company or above. Change the workflow's approvers to your CAB team.
2. **High-risk normal changes then go to the client's approvers**, who are emailed and approve in the [client portal](portal.md).
3. **The decision shows on the change**, with who decided and their comment. The first rejection rejects it. You can change a rejected change and submit it again.

Approval is an ordinary workflow, so you can change the policy there: by risk, type, client, or anything else about the change.

## Record how it went

1. After the work, click **Mark Implemented** and choose **How it went**: **Successful**, **Failed** or **Backed out**.
2. Write the **Post-implementation review** and click **Save Review**.

## See planned changes and freezes

**Desk → Changes** shows:

- **Planned changes:** the changes in the next four weeks, by day, with their risk and state.
- **Freeze windows:** periods when no normal changes may happen (emergencies still can), such as month-end or a client's busy season.

**To add a freeze** (you need `servicedesk:configure`): under **Freeze Windows**, give it a **Name**, choose who it's **For** (an organization), set **From** and **To**, and click **Add Freeze**. A freeze applies to the organization you chose and those below it. The remove button next to a freeze deletes it.

<Screenshot alt="Desk → Changes: the Planned changes calendar for the next four weeks with changes listed by day and their risk badges, and the Freeze windows card with one freeze and the Add Freeze form" />

## Track a problem

A problem is a ticket of the **Problem** type, with a **Problem** card. Use it when several incidents share a cause.

1. Create a ticket with **Problem** as its **Type**.
2. Link the incidents it caused. In the problem's **Linked Tickets** section, enter an incident's reference and choose **Incident (caused by this)**. Or, from an incident, link the problem as **Problem (its cause)**. Each ticket shows the other.
3. On the **Problem** card, fill in the **Root cause** and the **Workaround**, then click **Save Problem**.
4. Once the cause is known and there's a workaround, tick **Known error**. A workflow can then tell the people working the linked incidents, or reply to their requesters.
5. To share the fix, click **Draft a Knowledge Article From the Workaround** (you need permission to write knowledge articles, `kb:write`). Huxley drafts a "Known error: …" article with the symptoms, cause and workaround, tags it `known-error`, links it to the problem and submits it for review in the [knowledge base](knowledge.md).

<Video title="Planning and approving a change" summary="45–75s: create a Change ticket, answer the risk questions, fill in the plans and window, add an affected asset, submit it for approval, approve it as a CAB member, then mark it implemented and write the review" />

## Technical details

### Events

- `change.submitted`, `change.approved`, `change.rejected` and `change.implemented`. Each carries `reference`, `title`, `changeType`, `riskLevel`, `riskScore`, `plannedStart`, `plannedEnd`, `affectedAssets` (a count) and `state`.
- `problem.known_error`, when a problem is marked a known error, with the root cause, workaround and the number of linked incidents.

The `core.change.decide` workflow step records an approval outcome on a change.

### API

All under `/api/v1`:

- `GET`/`PUT /tickets/{id}/change` (`ticket:read`; `ticket:write` to change)
- `POST /tickets/{id}/change/submit`, `/implemented` `{ outcome }` and `/review` `{ review }` (`ticket:write`)
- `GET /tickets/{id}/change/impact`
- `GET /changes/questions` and `GET /changes/calendar?from=…&to=…`
- `GET`/`POST /change-freezes` and `DELETE /change-freezes/{id}` (`servicedesk:configure` to change)
- `GET`/`PUT /tickets/{id}/problem` `{ rootCause, workaround, knownError }`, and `POST /tickets/{id}/problem/article`
- Link incidents with `POST /tickets/{id}/links` `{ otherId, kind: "incident" }`

See the [API reference](https://docs.usehuxley.io/api/reference/) for every field.
