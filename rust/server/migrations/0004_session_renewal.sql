-- A renewal leaves earlier leases valid through their original deadlines.
DROP TRIGGER session_fence ON sessions;
CREATE TRIGGER session_fence BEFORE UPDATE OF expires ON sessions
    FOR EACH ROW WHEN (NEW.expires < OLD.expires OR NEW.expires <= now())
    EXECUTE FUNCTION drain_session();
CREATE TRIGGER session_delete_fence BEFORE DELETE ON sessions
    FOR EACH ROW EXECUTE FUNCTION drain_session();
