create function public.facts_retired_channel_guard()
returns trigger
language plpgsql
security invoker
set search_path = ''
as $guard$
begin
  if tg_op = 'UPDATE' and old.slug = 'registry' then
    if old.visibility = 'public' and new.visibility = 'private'
       and new.slug = old.slug and new.scope = old.scope
       and new.max_facts_version = old.max_facts_version then
      return new;
    end if;
    raise exception 'the retired provider registry is read-only'
      using errcode = 'check_violation';
  end if;
  if new.slug = 'registry' then
    raise exception 'the provider registry channel is retired'
      using errcode = 'check_violation';
  end if;
  return new;
end;
$guard$;

revoke all on function public.facts_retired_channel_guard() from public;

create trigger facts_retired_channel_guard
  before insert or update on public.facts_channel
  for each row execute function public.facts_retired_channel_guard();

update public.facts_channel
   set visibility = 'private'
 where slug = 'registry' and visibility = 'public';

notify pgrst, 'reload schema';
