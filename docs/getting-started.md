# Your first workflow

This tutorial walks you through building a small workflow in Huxley's visual editor, one click at a time. By the end you'll have a workflow that greets someone by name and sends you a notification, a test run to prove it works, a published version, and a form that starts it. It takes about fifteen minutes, and you don't need to write code.

**Who this is for:** anyone new to Huxley's automation engine, including technicians who have never built an automation before. If you already know the basics, go straight to [Workflows](workflows.md).

**Before you start:**

- You need to be allowed to build and publish workflows and forms. The **Owner** and **Administrator** roles can. Otherwise ask an administrator for these permissions in your organization: create and edit workflows (`workflow:write`), publish them (`workflow:publish`), run them (`workflow:run`) and create forms (`form:manage`).
- You need the **Engine** space on the rail. If you don't see it, you don't have any of the permissions above yet.

## A few words first

A **workflow** is a list of **steps** that Huxley carries out for you, in order. Something **starts** it: you clicking **Run**, a schedule, someone filling in a form, an email arriving, and so on. These are its **triggers**. A workflow can take **inputs** (information it's given when it starts, such as a person's name) and return **outputs** (what it worked out).

You change a workflow as a **draft**. Nothing you do to the draft affects anything until you **publish** it, which makes it a numbered **version**. Triggers always run the published version. Each time a workflow runs, Huxley keeps a record of the **run**: every step, what went in and what came out.

## 1. Create the workflow

1. On the rail, click **Engine**, then **Workflows** in the menu (under **Build**).
2. Click **New Workflow**.
3. Type a **Name**: *Greeter*. Huxley fills in the **Key** (`greeter`) for you. The key is how other workflows and forms refer to this one; you can leave it as it is.
4. If you see **Organization**, leave it on your own organization (your MSP). If you see **Project**, leave it empty.
5. Click **Create**.

<Screenshot alt="The New workflow dialog with Name 'Greeter', Key 'greeter', the Organization picker, an empty Project picker, the 'Start From a Template Instead' link and the Create button" />

The workflow's editor opens. Every new workflow starts with one example step, so you can see how the pieces fit together.

## 2. Find your way around the editor

The editor has three parts:

- **The bar along the top**: the workflow's name, then **Runs**, **Tags**, **Versions**, **Save Draft**, **Run**, **Publish v1** and **⋯** (more).
- **The canvas** in the middle: a flow chart of the workflow. It reads from **Start** at the top to **Finish** at the bottom. Between them is the example step, called **greet**. On the right of the canvas is a column called **If the run fails**, for steps that should run when something goes wrong; you can ignore it for now.
- **The side panel** on the right: details of whatever you've selected. With nothing selected, it shows the workflow's **Overview**.

<Screenshot alt="The editor for a new workflow named Greeter: the top bar with Runs, Tags, Versions, Saved, Run and Publish v1; the canvas showing Start, the greet step and Finish, with the 'If the run fails' column beside them; the Overview in the side panel" />

Click the **greet** step. The side panel now shows its settings. It's a **Transform** step: it works something out without talking to any other system. Its **Output** is:

```
Hello {{ inputs.name or 'world' }}
```

The part inside `{{ }}` is an **expression**: a small formula Huxley fills in when the workflow runs. `inputs.name` is the name the workflow was given; `or 'world'` means "use *world* if no name was given". So this step produces *Hello Ada* when the name is Ada. See [Expressions](expressions.md) when you want to know more.

## 3. Change the greeting

1. With **greet** selected, click into **Output** and change it to:

   ```
   Hello {{ inputs.name or 'world' }}, welcome to Huxley!
   ```

2. Click anywhere outside the field. The top bar shows **Unsaved changes**.
3. Click **Save Draft** (or press `Ctrl+S`, `⌘S` on a Mac). The button changes to **Saved**.

::: tip
As you type inside `{{ }}`, the editor suggests what you can use, such as `inputs.name`. If something's wrong, such as a typo in a name, it's underlined straight away.
:::

## 4. Add a step that notifies you

Now make the workflow tell you the greeting.

1. On the canvas, point at the line between **greet** and **Finish** and click the **+** that appears.
2. The side panel shows **Add a step**. In **Find a step**, type `notify` and pick **Notify** (under **Actions**).
3. The new step appears on the canvas, selected. In its settings:
   - Change **Step id** to `tell`. Other steps use the id to read this step's result.
   - In **To**, replace `role:admin` with `user:{{ actor.id }}`. `actor` is whoever started the run, so the notification goes to you.
   - In **Title**, type `{{ steps.greet.output }}`. That's the output of the **greet** step.
4. Click **Save Draft**.

<Screenshot alt="The Add a step panel with 'notify' typed in Find a step and the Notify step listed under Actions" />

<Screenshot alt="The Notify step selected on the canvas below greet, with its side panel showing Step id 'tell', To set to the user:actor.id expression and Title set to the steps.greet.output expression" />

If a step has a problem, such as a field it needs that's empty, it shows a badge on the canvas, and the count of problems appears next to the workflow's name. Click the count to see them. You can save a draft with problems, but you can't test or publish it until they're fixed.

## 5. Look at the outputs

Click **Finish** at the bottom of the canvas. The side panel shows **Outputs**: what the workflow hands back when it's done. The example already returns one output, **greeting**, set to `{{ steps.greet.output }}`. Leave it as it is. **Add Output** adds more.

## 6. Test it

A **test run** runs your saved draft without publishing anything, so you can try it safely.

1. Make sure the draft is saved (the button says **Saved**).
2. Click **Run** in the top bar.
3. In **Inputs**, replace `{}` with:

   ```json
   { "name": "Ada" }
   ```

4. Click **Test Run the Draft**.

<Screenshot alt="The Run Greeter dialog with Inputs set to a JSON object with name Ada, and the Test Run the Draft and Run Version buttons" />

Huxley opens the **run page**. It draws the workflow again and colours the path the run took: green for steps that succeeded, red for one that failed. Below it, each step lists its **Input** and **Output**. Open **greet** and you'll see *Hello Ada, welcome to Huxley!*. The bell on the rail shows your new notification.

<Screenshot alt="The run page of a successful test run: the run graph with Start, greet, tell and Finish in green, and the steps list below with greet expanded to show its Output 'Hello Ada, welcome to Huxley!'" />

If a step fails, its error is shown on that step. Go back to the workflow (the tab in the top bar, or its name on the run page), fix the step, save, and test again. On the run page, **Run Again From Here** on a step reruns the draft from that step, reusing the results of the steps before it.

## 7. Publish it

1. Back in the editor, click **Publish v1**.
2. Optionally type **Release notes**, such as *First version*.
3. Click **Publish Version 1**.

The workflow now has a published version 1. From now on, **Run** offers **Run Version 1**, which runs the published version. Changing the draft again changes nothing until you publish version 2, and every version is kept under **Versions**.

## 8. Make a form that starts it

A **form** collects answers from someone and starts the workflows that listen for it. The answers become the workflow's inputs, so a field named `name` fills in `inputs.name`.

1. On the rail, click **Engine**, then **Forms**.
2. Click **New Form**, type the **Name** *Greeting request* (the **Key** becomes `greeting-request`), pick the same **Organization** as the workflow, and click **Create**. The form designer opens.
3. Click **Add a Field** and pick **Text**.
4. In the field's settings, set **Label** to *Your name* and **Name in workflows** to `name`.
5. Click **Publish v1**, then **Publish Version 1**.

<Screenshot alt="The form designer for 'Greeting request' with one Text field labelled 'Your name', and its Field settings panel showing Name in workflows set to 'name'" />

Now tell the workflow to start when the form is submitted:

1. Open the *Greeter* workflow again (**Engine → Workflows**, then click it).
2. Click **Start** at the top of the canvas. The side panel shows **What starts this workflow**, with the **Manual** trigger every workflow has.
3. Under **Add a trigger**, choose **Form**.
4. In **Form key**, type `greeting-request`.
5. Click **Save Draft**, then **Publish v2** and **Publish Version 2**.

<Screenshot alt="The Start panel 'What starts this workflow' with a Manual trigger and a new Form trigger whose Form key is 'greeting-request'" />

## 9. Try it

1. Go to **Engine → Forms**, open *Greeting request*, and from **⋯** choose **Fill It In**.
2. Type your name and submit the form.
3. Check your notifications: the bell shows *Hello …, welcome to Huxley!*.
4. Open **Engine → Runs** to see the run the form started.

To let people outside Huxley fill it in, use **⋯ → Public Links…** on the form. To offer it to your clients, tick **Offer in the client portal** in the form's details. See [Forms](forms.md).

<Video title="Your first workflow" summary="3–4 minutes: create the Greeter workflow, change the greet step, add a Notify step with +, save, test-run it with a name, read the run page, publish, build a one-field form, add a Form trigger on Start, publish again and fill in the form" />

## What next

- **[Workflows](workflows.md):** everything the editor can do, every trigger and every step.
- **[Templates](workflows.md#start-from-a-template):** start from a ready-made workflow instead of a blank one.
- **[Integrations](integrations.md):** connect Microsoft 365, your RMM or any API, and call it from a step.
- **[Scripts and runners](runners.md):** run PowerShell, Python or JavaScript from a workflow.
- **[The assistant](assistant.md):** describe the workflow you want and let AI draft it.
- **[Workflows as code](workflows.md#workflows-as-code):** keep workflows in Git and publish them from CI.
