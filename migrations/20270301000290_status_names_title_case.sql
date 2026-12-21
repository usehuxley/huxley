-- The seeded ticket and project task statuses in Title Case (sc-206).
-- Only a seeded type's status still carrying its seeded key and name is
-- renamed: one someone has renamed keeps its name.
UPDATE sd_statuses s
   SET name = v.new_name
  FROM (VALUES
        ('in_progress', 'In progress', 'In Progress'),
        ('waiting_client', 'Waiting on client', 'Waiting on Client'),
        ('waiting_vendor', 'Waiting on third party', 'Waiting on Third Party'),
        ('to_do', 'To do', 'To Do')
       ) AS v(key, old_name, new_name),
       sd_ticket_types t
 WHERE t.id = s.type_id
   AND t.is_system
   AND t.key IN ('incident', 'service_request', 'problem', 'change', 'project_task')
   AND s.key = v.key
   AND s.name = v.old_name;
